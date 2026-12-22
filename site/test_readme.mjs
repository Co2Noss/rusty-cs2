#!/usr/bin/env node
// Offline checks for the README parsing used by site/build.mjs.
// Run with: node site/test_readme.mjs

import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { headingWords, parseFeatureSections, parseTopLevelSections } from './lib/readme.mjs';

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
check(currentSections.has('Why the Name RustRPC?'), 'current README should have the name story');
check(
  currentSections.has('Why the CS2 config file is safe'),
  'current README should have the safety story',
);
check(
  currentSections.get('Why the Name RustRPC?').includes('RPC'),
  'name story body should be captured',
);
check(
  currentSections.get('Why the CS2 config file is safe').includes('Game State Integration'),
  'safety story body should be captured',
);
check(
  !/^##\s/m.test(currentSections.get('Why the CS2 config file is safe')),
  'story bodies should stop at the next top-level heading',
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
check(
  currentFeatures.some((feature) => feature.title === 'Card content picker'),
  'README should list the card content picker feature',
);
check(
  content.repo === 'Co2Noss/rusty-cs2',
  'content.json repo should be Co2Noss/rusty-cs2',
);

// Old-style README without emoji headings.
const oldReadme = `# RustRPC

## Why the Name RustRPC?

RPC stands for Remote Procedure Call.

## Why the CS2 config file is safe

Game State Integration is a Valve feature.

## Features

### Live CS2 presence

- Show the map and score.

### Route Options

- Block far relays.

## Build and run

\`\`\`powershell
cargo build --release
\`\`\`
`;
const oldFeatures = parseFeatureSections(oldReadme);
const oldSections = parseTopLevelSections(oldReadme);
check(oldFeatures.length === 2, 'old README should list two features');
check(
  oldFeatures[0].title === 'Live CS2 presence' && oldFeatures[0].id === 'live-cs2-presence',
  'old feature title and id',
);
check(oldFeatures[1].title === 'Route Options', 'old feature heading should be kept');
check(oldSections.get('Why the Name RustRPC?') === 'RPC stands for Remote Procedure Call.', 'old story body');
check(
  oldSections.get('Why the CS2 config file is safe').startsWith('Game State Integration'),
  'old safety story body',
);
check(
  !oldSections.get('Why the CS2 config file is safe').includes('Live CS2 presence'),
  'story bodies should stop at the next top-level heading',
);

// Emoji on both section and feature headings.
const emojiReadme = `## 🧰 Features

### 🎯 Live CS2 presence

- Show the map and score.

### Route Options

- Block far relays.

## 📝 License

GPL-3.0-or-later
`;
const emojiFeatures = parseFeatureSections(emojiReadme);
check(emojiFeatures.length === 2, 'emoji README should list two features');
check(emojiFeatures[0].title === 'Live CS2 presence', 'leading emoji should be dropped from feature titles');
check(emojiFeatures[1].title === 'Route Options', 'plain feature title should be unchanged');
check(headingWords('🗺️ Map') === 'Map', 'headingWords should drop emoji and keep words');
check(headingWords('  Route Options') === 'Route Options', 'headingWords should keep plain headings');
check(
  parseTopLevelSections('## 🧹 Card parts reference\n\nText').has('Card parts reference'),
  'emoji top-level heading should be stored by its words',
);

console.log(`README parser tests passed (${checks} checks).`);
