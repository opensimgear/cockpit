import assert from 'node:assert/strict';
import { until } from '../../scripts/reactive/cdp.mjs';

export function turnOutcome(page, outcome, prompt) {
  return page.evaluate(`[...document.querySelectorAll('[data-turn-outcome="${outcome}"]')]
    .some(turn => turn.querySelector('.user-message')?.textContent.includes(${JSON.stringify(prompt)}))`);
}

export const invalidMediaPrompt = 'Reply in the declared stream format';
const unexpectedAnswer = 'This reply was sent as plain text.';

export function sendInvalidMediaReply(response) {
  response.writeHead(200, { 'Content-Type': 'text/plain' });
  response.end(JSON.stringify({message:{role:'assistant', content:unexpectedAnswer}, done:true}) + '\n');
}

export async function verifyInvalidMediaFailure(page, ask, checkFixture) {
  await ask(invalidMediaPrompt);
  const outcome = await until(async () => {
    checkFixture();
    if (await turnOutcome(page, 'completed', invalidMediaPrompt)) return 'completed';
    if (await turnOutcome(page, 'failed', invalidMediaPrompt)) return 'failed';
    return null;
  });
  assert.equal(outcome, 'failed', 'A reply with the wrong media type must fail before body decoding.');
  const details = await page.evaluate(`(() => {
    const turn = [...document.querySelectorAll('[data-turn-outcome="failed"]')]
      .find(row => row.querySelector('.user-message')?.textContent.includes(${JSON.stringify(invalidMediaPrompt)}));
    return { alert: turn?.querySelector('[role="alert"]')?.textContent, hasAnswer: !!turn?.querySelector('.answer') };
  })()`);
  assert.match(details.alert, /did not return a streaming chat response/i);
  assert.equal(details.hasAnswer, false);
}

export async function stopAfterPartialReply(page, response, prompt, stop) {
  const text = 'This part of the answer arrived before Stop.';
  response.writeHead(200, { 'Content-Type': 'application/x-ndjson' });
  response.write(JSON.stringify({message:{role:'assistant', content:text}, done:false}) + '\n');
  await until(() => page.evaluate(`document.querySelector('#assistant-streaming-text')?.textContent === ${JSON.stringify(text)}`));
  await stop();
  await until(() => turnOutcome(page, 'stopped', prompt));
  const answer = await page.evaluate(`[...document.querySelectorAll('[data-turn-outcome="stopped"]')]
    .find(turn => turn.querySelector('.user-message')?.textContent.includes(${JSON.stringify(prompt)}))
    ?.querySelector('.answer')?.textContent`);
  assert.equal(answer, text, 'A stopped turn keeps the partial answer already shown in the drawer.');
}

export async function verifyFailedTurns({page, ask, failStream, checkFixture, profiles, operationId, profileName}) {
  const fail = async (prompt, partial, rawError, {receiptSelector = null, trailingText = []} = {}) => {
    await ask(prompt);
    await until(() => {
      checkFixture();
      return page.evaluate(`document.querySelector('#assistant-streaming-text')?.textContent === ${JSON.stringify(partial)}`);
    });
    failStream(rawError, trailingText);
    await until(() => turnOutcome(page, 'failed', prompt));
    if (receiptSelector) {
      await until(() => page.evaluate(`!!document.querySelector(${JSON.stringify(receiptSelector)})`));
    }
    const turn = await page.evaluate(`(() => {
      const article = [...document.querySelectorAll('[data-turn-outcome="failed"]')]
        .find(item => item.querySelector('.user-message')?.textContent.includes(${JSON.stringify(prompt)}));
      const selector = ${JSON.stringify(receiptSelector)};
      return {
        alert: article?.querySelector('[role="alert"]')?.textContent ?? '',
        answer: article?.querySelector('.answer')?.textContent ?? '',
        pending: !!document.querySelector('.user-message.pending'),
        receipt: !!selector && !!article?.querySelector(selector),
      };
    })()`);
    assert.match(turn.alert, /^Turn failed\./);
    assert.equal(turn.alert.includes(rawError), false);
    assert.equal(turn.answer, partial + trailingText.join(''));
    assert.equal(turn.pending, false, 'The failed turn must be settled.');
    return turn;
  };
  const recover = async prompt => {
    await ask(prompt);
    await until(() => turnOutcome(page, 'completed', prompt));
  };
  await fail('Fail after partial output', 'Partial fixture answer', 'fixture secret upstream detail', {
    trailingText: [' with another fragment', ' before interruption'],
  });
  await recover('Ask after failed turn');
  const failedAfterCommit = await fail('Fail after completed tool', 'Partial after commit',
    'fixture secret after completed operation', {
      receiptSelector: `[data-operation-id="${operationId}"][data-phase="completed"]`,
    });
  assert.equal(failedAfterCommit.receipt, true, 'The completed operation receipt must stay on the failed turn.');
  assert.ok((await profiles()).some(profile => profile.name === profileName));
  await recover('Ask after committed failure');
}
