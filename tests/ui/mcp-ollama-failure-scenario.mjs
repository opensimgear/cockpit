import assert from 'node:assert/strict';
import { until } from '../../scripts/reactive/cdp.mjs';

export function turnOutcome(page, outcome, prompt) {
  return page.evaluate(`[...document.querySelectorAll('[data-turn-outcome="${outcome}"]')]
    .some(turn => turn.querySelector('.user-message')?.textContent.includes(${JSON.stringify(prompt)}))`);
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
