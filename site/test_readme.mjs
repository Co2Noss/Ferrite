#!/usr/bin/env node
// Offline checks for the README parsing used by site/build.mjs.
// Run with: node site/test_readme.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { headingWords, parseFeatureSections, parseTopLevelSections } from './lib/readme.mjs';
import { slugify } from './lib/markdown.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const readme = fs.readFileSync(path.join(root, 'README.md'), 'utf8');
const content = JSON.parse(fs.readFileSync(path.join(root, 'site', 'content.json'), 'utf8'));

let checks = 0;
const check = (condition, message) => {
  checks += 1;
  assert.ok(condition, message);
};

// Current README: emoji section headings still find the Features section and
// both About stories.
const currentFeatures = parseFeatureSections(readme);
const currentSections = parseTopLevelSections(readme);
check(currentFeatures.length >= 1, 'current README should have at least one feature section');
check(currentSections.has('Why the Name Ferrite?'), 'current README should have the name story');
check(
  currentSections.has('The Swiss Army Knife for Windows 11'),
  'current README should have the Swiss Army story',
);
check(
  currentSections.get('Why the Name Ferrite?').includes('ferrite'),
  'name story body should be captured',
);

// Every feature override in content.json must match a plain README feature title.
for (const title of Object.keys(content.features || {})) {
  check(
    currentFeatures.some((feature) => feature.title === title),
    `content.json feature override "${title}" should match a README feature heading`,
  );
}
check(
  currentFeatures.every((feature) => !/^[^\p{L}\p{N}]/u.test(feature.title)),
  'feature titles should not start with an icon',
);
check(
  currentFeatures.every((feature) => !/^##\s/m.test(feature.markdown)),
  'a feature section must stop at the next top-level heading',
);

// Old-style README without emoji, like the v0.3.0 tag.
const oldReadme = `# Ferrite

## Why the Name Ferrite?

Ferrite is an iron-based compound.

## The Swiss Army Knife for Windows 11

One window for the tools you need.

## Features

### Diagnostics

- Run DISM and SFC.

### Disk tools

- Check drive health.

## Build and run

\`\`\`powershell
cargo build --release
\`\`\`
`;
const oldFeatures = parseFeatureSections(oldReadme);
const oldSections = parseTopLevelSections(oldReadme);
check(oldFeatures.length === 2, 'old README should list two features');
check(
  oldFeatures[0].title === 'Diagnostics' && oldFeatures[0].id === 'diagnostics',
  'old feature title and id',
);
check(oldFeatures[1].title === 'Disk tools', 'old feature heading should be kept');
check(oldSections.get('Why the Name Ferrite?') === 'Ferrite is an iron-based compound.', 'old story body');
check(
  oldSections.get('The Swiss Army Knife for Windows 11').startsWith('One window'),
  'old Swiss Army body',
);
check(
  !oldSections.get('The Swiss Army Knife for Windows 11').includes('Diagnostics'),
  'story bodies should stop at the next top-level heading',
);

// Emoji on both section and feature headings.
const emojiReadme = `## 🧰 Features

### 🧩 Diagnostics

- Run DISM and SFC.

### Startup apps

- See what starts with Windows.

## 📝 License

GPL-3.0-or-later
`;
const emojiFeatures = parseFeatureSections(emojiReadme);
check(emojiFeatures.length === 2, 'emoji README should list two features');
check(emojiFeatures[0].title === 'Diagnostics', 'leading emoji should be dropped from feature titles');
check(emojiFeatures[1].title === 'Startup apps', 'plain feature title should be unchanged');
check(headingWords('🗺️ Map') === 'Map', 'headingWords should drop emoji and keep words');
check(headingWords('  Disk tools') === 'Disk tools', 'headingWords should keep plain headings');
check(
  parseTopLevelSections('## 🧹 About elevated cleanup categories\n\nText').has(
    'About elevated cleanup categories',
  ),
  'emoji top-level heading should be stored by its words',
);
check(
  slugify('Event log & reliability') === 'event-log--reliability',
  'README anchors should keep the double hyphen GitHub makes for an ampersand',
);
check(
  slugify('Files, caches & privacy') === 'files-caches--privacy',
  'README anchors should match GitHub punctuation handling',
);

console.log(`README parser tests passed (${checks} checks).`);
