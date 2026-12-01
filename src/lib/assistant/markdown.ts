const escape = (text: string): string => text.replace(/[&<>"']/g, character =>
  ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[character]!);

function safeLink(value: string): string | null {
  const link = value.trim();
  return /^(https?:\/\/|mailto:)[^\s\u0000-\u001f\u007f]+$/i.test(link) ? escape(link) : null;
}

/** Render model text using generated markup only. Raw HTML and image loads stay inert. */
export function markdownInline(text: string, depth = 0): string {
  if (depth > 8) return escape(text);
  const tokens = /\\([\\`*{}\[\]()#+.!_>~-])|(`+)([\s\S]*?)\2|!\[([^\]]*)\]\([^\n)]*\)|\[([^\]]+)\]\(([^\s)]+)(?:\s+"[^"]*")?\)|\*\*([^\n]+?)\*\*(?!\*)|__([^\n]+?)__(?!_)|~~([^\n]+?)~~|\*([^\n*]+)\*|_([^\n_]+)_|<(https?:\/\/[^\s<>]+)>|\n/g;
  let html = '', start = 0;
  for (const token of text.matchAll(tokens)) {
    html += escape(text.slice(start, token.index));
    const [, escaped, ticks, code, alt, label, url, bold, boldUnderscore, strike, italic, italicUnderscore, autolink] = token;
    if (escaped) html += escape(escaped);
    else if (ticks) html += `<code>${escape(code.replace(/\n/g, ' '))}</code>`;
    else if (alt !== undefined) html += escape(alt);
    else if (label !== undefined) {
      const link = safeLink(url);
      const content = markdownInline(label, depth + 1);
      html += link ? `<a href="${link}" target="_blank" rel="noopener noreferrer">${content}</a>` : content;
    } else if (bold || boldUnderscore) html += `<strong>${markdownInline(bold || boldUnderscore, depth + 1)}</strong>`;
    else if (strike) html += `<del>${markdownInline(strike, depth + 1)}</del>`;
    else if (italic || italicUnderscore) html += `<em>${markdownInline(italic || italicUnderscore, depth + 1)}</em>`;
    else if (autolink) html += `<a href="${safeLink(autolink)}" target="_blank" rel="noopener noreferrer">${escape(autolink)}</a>`;
    else html += '<br>';
    start = token.index! + token[0].length;
  }
  return html + escape(text.slice(start));
}

const listItem = /^\s{0,3}([-+*]|\d+[.)])\s+(.+)$/;
const fence = /^\s{0,3}(`{3,}|~{3,})(.*)$/;
const heading = /^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$/;
const rule = /^\s{0,3}(?:\*\s*){3,}$|^\s{0,3}(?:-\s*){3,}$|^\s{0,3}(?:_\s*){3,}$/;
const quote = /^\s{0,3}>\s?/;
const tableDivider = /^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$/;

function cells(line: string): string[] {
  return line.trim().replace(/^\||\|$/g, '').split('|').map(cell => cell.trim());
}

function startsBlock(line: string): boolean {
  return !line.trim() || fence.test(line) || heading.test(line) || rule.test(line)
    || quote.test(line) || listItem.test(line);
}

export function renderMarkdown(text: string, depth = 0): string {
  if (depth > 8) return `<p>${escape(text)}</p>`;
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  const blocks: string[] = [];
  for (let index = 0; index < lines.length;) {
    const line = lines[index];
    if (!line.trim()) { index += 1; continue; }
    const fenced = line.match(fence);
    const title = line.match(heading);
    if (fenced) {
      const marker = fenced[1], code: string[] = [];
      index += 1;
      while (index < lines.length && !new RegExp(`^\\s{0,3}${marker[0]}{${marker.length},}\\s*$`).test(lines[index])) {
        code.push(lines[index++]);
      }
      if (index < lines.length) index += 1;
      blocks.push(`<pre><code>${escape(code.join('\n'))}</code></pre>`);
    } else if (title) {
      blocks.push(`<h${title[1].length}>${markdownInline(title[2])}</h${title[1].length}>`);
      index += 1;
    } else if (rule.test(line)) {
      blocks.push('<hr>');
      index += 1;
    } else if (quote.test(line)) {
      const content: string[] = [];
      while (index < lines.length && quote.test(lines[index])) content.push(lines[index++].replace(quote, ''));
      blocks.push(`<blockquote>${renderMarkdown(content.join('\n'), depth + 1)}</blockquote>`);
    } else if (listItem.test(line)) {
      const ordered = /^\d/.test(line.match(listItem)![1]);
      const tag = ordered ? 'ol' : 'ul', items: string[] = [];
      const first = ordered ? Number.parseInt(line.match(listItem)![1], 10) : 1;
      while (index < lines.length) {
        const item = lines[index].match(listItem);
        if (!item || /^\d/.test(item[1]) !== ordered) break;
        const content = [item[2]];
        index += 1;
        while (index < lines.length && /^\s{2,}\S/.test(lines[index]) && !listItem.test(lines[index])) {
          content.push(lines[index++].trim());
        }
        items.push(`<li>${markdownInline(content.join('\n'))}</li>`);
      }
      const start = ordered && first !== 1 ? ` start="${first}"` : '';
      blocks.push(`<${tag}${start}>${items.join('')}</${tag}>`);
    } else if (line.includes('|') && index + 1 < lines.length && tableDivider.test(lines[index + 1])) {
      const headers = cells(line);
      index += 2;
      const rows: string[] = [];
      while (index < lines.length && lines[index].trim() && lines[index].includes('|')) {
        const values = cells(lines[index++]);
        rows.push(`<tr>${headers.map((_, column) => `<td>${markdownInline(values[column] ?? '')}</td>`).join('')}</tr>`);
      }
      blocks.push(`<table><thead><tr>${headers.map(value => `<th>${markdownInline(value)}</th>`).join('')}</tr></thead><tbody>${rows.join('')}</tbody></table>`);
    } else {
      const content = [line];
      index += 1;
      while (index < lines.length && !startsBlock(lines[index])) {
        if (lines[index].includes('|') && index + 1 < lines.length && tableDivider.test(lines[index + 1])) break;
        content.push(lines[index++]);
      }
      blocks.push(`<p>${markdownInline(content.join('\n'))}</p>`);
    }
  }
  return blocks.join('');
}
