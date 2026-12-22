// Small Markdown renderer for the README feature sections and release notes.
// It covers the syntax used in this repository: headings, paragraphs, lists,
// tables, code fences, inline code, bold, italic, links, and autolinks.
// Every piece of text is escaped. Links are limited to safe URL schemes.

export function escapeHtml(value) {
  return String(value ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

export function slugify(text) {
  // Match GitHub heading anchors: drop punctuation, turn each space into a
  // hyphen, and keep repeated hyphens (for example `&` leaves `--`).
  return String(text)
    .toLowerCase()
    .trim()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/\s/g, '-');
}

function safeUrl(raw, ctx) {
  const url = String(raw ?? '').trim();
  if (!url) return '#';
  if (/^(https?:|mailto:)/i.test(url)) return url;
  if (url.startsWith('#')) return url;
  if (/^[a-z][a-z0-9+.-]*:/i.test(url)) return '#';
  const repoUrl = ctx && ctx.repoUrl;
  if (!repoUrl) return '#';
  return `${repoUrl}/blob/main/${url.replace(/^\.?\//, '').replace(/^\/+/, '')}`;
}

function applyEmphasis(escaped) {
  return escaped
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, '$1<em>$2</em>');
}

function linkHtml(label, url, ctx) {
  const href = safeUrl(url, ctx);
  const labelHtml = applyEmphasis(escapeHtml(label));
  const external = /^https?:\/\//i.test(href);
  const attrs = external ? ' target="_blank" rel="noopener noreferrer"' : '';
  return `<a href="${escapeHtml(href)}"${attrs}>${labelHtml}</a>`;
}

export function renderInline(text, ctx = {}) {
  const codes = [];
  const links = [];
  let s = String(text ?? '');
  s = s.replace(/`([^`\n]+)`/g, (_, code) => {
    codes.push(`<code>${escapeHtml(code)}</code>`);
    return `\u0000C${codes.length - 1}\u0000`;
  });
  s = s.replace(/!\[([^\]\n]*)\]\(([^)\s]+)\)/g, (_, alt) => escapeHtml(alt));
  s = s.replace(/\[([^\]\n]+)\]\(([^)\s]+)\)/g, (_, label, url) => {
    links.push(linkHtml(label, url, ctx));
    return `\u0000L${links.length - 1}\u0000`;
  });
  s = s.replace(/<(https?:\/\/[^>\s]+)>/g, (_, url) => {
    links.push(linkHtml(url, url, ctx));
    return `\u0000L${links.length - 1}\u0000`;
  });
  s = s.replace(/(^|[\s(])(https?:\/\/[^\s<>()]+)/g, (_, lead, url) => {
    let clean = url;
    let trail = '';
    const tail = clean.match(/[.,;:!?]+$/);
    if (tail) {
      trail = tail[0];
      clean = clean.slice(0, -trail.length);
    }
    links.push(linkHtml(clean, clean, ctx));
    return `${lead}\u0000L${links.length - 1}\u0000${trail}`;
  });
  s = escapeHtml(s);
  s = applyEmphasis(s);
  s = s.replace(/\u0000L(\d+)\u0000/g, (_, i) => links[Number(i)]);
  s = s.replace(/\u0000C(\d+)\u0000/g, (_, i) => codes[Number(i)]);
  return s;
}

function isTableSeparator(line) {
  return /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)+\|?\s*$/.test(line);
}

function splitTableRow(line) {
  return line
    .trim()
    .replace(/^\|/, '')
    .replace(/\|$/, '')
    .split('|')
    .map((cell) => cell.trim());
}

function renderTable(lines, start, ctx) {
  const header = splitTableRow(lines[start]);
  const rows = [];
  let i = start + 2;
  while (i < lines.length && lines[i].trim() && lines[i].includes('|')) {
    rows.push(splitTableRow(lines[i]));
    i++;
  }
  const headHtml = header.map((cell) => `<th>${renderInline(cell, ctx)}</th>`).join('');
  const bodyHtml = rows
    .map((row) => `<tr>${row.map((cell) => `<td>${renderInline(cell, ctx)}</td>`).join('')}</tr>`)
    .join('');
  const html = `<div class="md-table"><table><thead><tr>${headHtml}</tr></thead><tbody>${bodyHtml}</tbody></table></div>`;
  return { html, next: i };
}

const LIST_ITEM = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/;

// Renders one list block. Nested items (deeper indentation) become child lists.
function renderList(lines, start, ctx) {
  const first = lines[start].match(LIST_ITEM);
  const baseIndent = first[1].length;
  const ordered = /^\d/.test(first[2]);
  const items = [];
  let i = start;

  while (i < lines.length) {
    const line = lines[i];
    const match = line.match(LIST_ITEM);

    if (match) {
      const indent = match[1].length;
      if (indent < baseIndent) break;
      if (indent > baseIndent && items.length > 0) {
        const child = renderList(lines, i, ctx);
        items[items.length - 1].children.push(child.html);
        i = child.next;
        continue;
      }
      const isOrdered = /^\d/.test(match[2]);
      if (indent === baseIndent && isOrdered !== ordered) break;
      items.push({ text: [match[3]], children: [] });
      i++;
      continue;
    }

    if (line.trim() === '') {
      let j = i + 1;
      while (j < lines.length && lines[j].trim() === '') j++;
      const next = j < lines.length ? lines[j].match(LIST_ITEM) : null;
      if (next && next[1].length >= baseIndent) {
        i = j;
        continue;
      }
      break;
    }

    if (items.length > 0 && /^\s+/.test(line) && line.match(/^\s*/)[0].length > baseIndent) {
      items[items.length - 1].text.push(line.trim());
      i++;
      continue;
    }

    break;
  }

  const tag = ordered ? 'ol' : 'ul';
  const body = items
    .map((item) => {
      const text = renderInline(item.text.join(' '), ctx);
      const children = item.children.length ? `\n${item.children.join('\n')}` : '';
      return `<li>${text}${children}</li>`;
    })
    .join('\n');
  return { html: `<${tag}>\n${body}\n</${tag}>`, next: i };
}

export function renderBlocks(markdown, ctx = {}) {
  const lines = String(markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  const out = [];
  let paragraph = [];

  const flush = () => {
    if (paragraph.length) {
      out.push(`<p>${renderInline(paragraph.join(' '), ctx)}</p>`);
      paragraph = [];
    }
  };

  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      flush();
      i++;
      continue;
    }

    if (/^```/.test(trimmed)) {
      flush();
      const code = [];
      i++;
      while (i < lines.length && !/^```/.test(lines[i].trim())) {
        code.push(lines[i]);
        i++;
      }
      i++;
      out.push(`<pre><code>${escapeHtml(code.join('\n'))}</code></pre>`);
      continue;
    }

    const heading = trimmed.match(/^(#{1,6})\s+(.+?)\s*#*$/);
    if (heading) {
      flush();
      const level = Math.min(6, Math.max(3, heading[1].length));
      out.push(`<h${level}>${renderInline(heading[2], ctx)}</h${level}>`);
      i++;
      continue;
    }

    if (trimmed.includes('|') && i + 1 < lines.length && isTableSeparator(lines[i + 1])) {
      flush();
      const table = renderTable(lines, i, ctx);
      out.push(table.html);
      i = table.next;
      continue;
    }

    if (LIST_ITEM.test(line)) {
      flush();
      const list = renderList(lines, i, ctx);
      out.push(list.html);
      i = list.next;
      continue;
    }

    paragraph.push(trimmed);
    i++;
  }

  flush();
  return out.join('\n');
}

// One-sentence summary used when content.json has no curated summary for a
// README feature heading. New sections still get a readable card on their own.
export function deriveSummary(markdown, maxLength = 170) {
  const lines = String(markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  for (const raw of lines) {
    const line = raw.trim();
    if (!line || line.startsWith('|') || line.startsWith('#') || line.startsWith('```')) continue;
    if (/^[-*_]{3,}$/.test(line)) continue;
    const text = line
      .replace(/^([-*+]|\d+[.)])\s+/, '')
      .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
      .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
      .replace(/<((?:https?:\/\/)[^>]+)>/g, '$1')
      .replace(/`([^`]+)`/g, '$1')
      .replace(/\*\*([^*]+)\*\*/g, '$1')
      .replace(/\*([^*]+)\*/g, '$1')
      .replace(/\s+/g, ' ')
      .trim();
    if (!text) continue;
    const sentence = text.match(/^(.+?[.!?])(?:\s|$)/);
    let summary = sentence ? sentence[1] : text;
    if (summary.length > maxLength) {
      summary = `${summary.slice(0, maxLength - 1).replace(/\s+\S*$/, '')}…`;
    }
    return summary;
  }
  return '';
}
