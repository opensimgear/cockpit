import assert from 'node:assert/strict';
import test from 'node:test';
import { renderMarkdown } from './markdown.ts';

test('assistant Markdown renders readable blocks, inline syntax and incomplete streamed fences', () => {
  const html = renderMarkdown('# Status\n\n**Saved** with *one* `change`.\n\n- First\n- Second\n\n3. Three\n4. Four\n\n> Review this.\n\n| Item | State |\n| --- | --- |\n| Profile | Saved |\n\n---\n\n```json\n{"ready":true}');
  for (const part of ['<h1>Status</h1>', '<strong>Saved</strong>', '<em>one</em>', '<code>change</code>',
    '<ul><li>First</li><li>Second</li></ul>', '<ol start="3">', '<blockquote><p>Review this.</p></blockquote>',
    '<th>Item</th>', '<td>Saved</td>', '<hr>', '<pre><code>{&quot;ready&quot;:true}</code></pre>']) {
    assert.ok(html.includes(part), part);
  }
});

test('model HTML, executable links and image sources never become active markup', () => {
  const html = renderMarkdown('<script>alert(1)</script>\n\n[run](javascript:alert) [encoded](java&#115;cript:alert) ![device](https://track.example/image.png)\n\n[safe](https://example.com/?x=1&y=2) <https://example.com/path>\n\n`<img src=x onerror=alert(1)>`');
  assert.ok(html.includes('&lt;script&gt;'));
  assert.ok(html.includes('&lt;img'));
  assert.ok(html.includes('href="https://example.com/?x=1&amp;y=2"'));
  assert.ok(html.includes('rel="noopener noreferrer"'));
  assert.doesNotMatch(html, /<script|<img|href="javascript|href="java&|track\.example/);
});

test('escaped delimiters, inline code and nested formatting preserve text safely', () => {
  assert.equal(renderMarkdown('\\*literal\\* and **bold *inside***\nnext'), '<p>*literal* and <strong>bold <em>inside</em></strong><br>next</p>');
  assert.equal(renderMarkdown('[bad](file:///private) ~~old~~'), '<p>bad <del>old</del></p>');
});
