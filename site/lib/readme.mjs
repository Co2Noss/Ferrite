// README section parsing shared by the site build and its offline tests.
// Section headings can start with an icon emoji. The site matches sections
// and features by their words, so leading symbols are dropped first.

import { slugify } from './markdown.mjs';

export function headingWords(raw) {
  return String(raw ?? '').replace(/^[^\p{L}\p{N}]+/u, '').trim();
}

export function parseFeatureSections(markdown) {
  const lines = String(markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  const start = lines.findIndex((line) => {
    const heading = line.match(/^##\s+(.+?)\s*$/);
    return heading !== null && headingWords(heading[1]) === 'Features';
  });
  if (start === -1) return [];
  let end = lines.length;
  for (let i = start + 1; i < lines.length; i++) {
    if (/^##\s+/.test(lines[i])) {
      end = i;
      break;
    }
  }
  const sections = [];
  let current = null;
  for (const line of lines.slice(start + 1, end)) {
    // A leading emoji is dropped from feature headings too, so the plain title
    // still matches the card title and the lookup key in site/content.json.
    const heading = line.match(/^###\s+(.+?)\s*$/);
    if (heading) {
      if (current) sections.push(current);
      current = { title: headingWords(heading[1]), lines: [] };
    } else if (current) {
      current.lines.push(line);
    }
  }
  if (current) sections.push(current);
  return sections
    .map((section) => ({
      title: section.title,
      id: slugify(section.title),
      markdown: section.lines.join('\n').trim(),
    }))
    .filter((section) => section.title && section.markdown);
}

export function parseTopLevelSections(markdown) {
  const lines = String(markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  const sections = new Map();
  let current = null;
  for (const line of lines) {
    const heading = line.match(/^##\s+(.+?)\s*$/);
    if (heading) {
      current = headingWords(heading[1]);
      if (!sections.has(current)) sections.set(current, []);
      continue;
    }
    if (current) sections.get(current).push(line);
  }
  for (const [title, body] of sections) {
    sections.set(title, body.join('\n').trim());
  }
  return sections;
}
