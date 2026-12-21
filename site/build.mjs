#!/usr/bin/env node
// Builds the static Ferrite website into _site/.
//
// Inputs:
//   Cargo.toml              package version
//   README.md               About sections and feature list under "## Features"
//   docs/screenshots/       sanitized screenshots (auto-discovered)
//   site/media/             optional GIFs and short videos (auto-discovered)
//   site/content.json       links, summaries, icons, captions, order
//   site/static/            styles.css and app.js
//   git tags                README history used for "New in vX" badges
//   GitHub Releases API     download links, release notes, release history
//
// The script uses only Node built-ins and never fails the build when the
// network or git history is missing; it falls back to local data.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

import { deriveSummary, escapeHtml, renderBlocks, slugify } from './lib/markdown.mjs';
import { icon, pickIcon } from './lib/icons.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..');
const outDir = path.join(root, '_site');

const IMAGE_EXTS = new Set(['.png', '.jpg', '.jpeg', '.webp', '.gif', '.avif']);
const VIDEO_EXTS = new Set(['.mp4', '.webm']);

// ---------------------------------------------------------------------------
// Small helpers

function readText(relativePath) {
  return fs.readFileSync(path.join(root, relativePath), 'utf8');
}

function git(args) {
  try {
    const output = execFileSync('git', args, {
      cwd: root,
      encoding: 'utf8',
      timeout: 15000,
      stdio: ['ignore', 'pipe', 'ignore'],
    });
    return output.replace(/\r\n/g, '\n');
  } catch {
    return null;
  }
}

function safeExternal(value) {
  const url = String(value ?? '').trim();
  return /^https?:\/\//i.test(url) ? url : '';
}

function formatBytes(bytes) {
  if (!bytes || bytes < 0) return '';
  const units = ['B', 'KB', 'MB', 'GB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  const digits = value >= 100 || unit === 0 ? 0 : 1;
  return `${value.toFixed(digits)} ${units[unit]}`;
}

function formatDate(input) {
  const date = input instanceof Date ? input : new Date(input);
  if (Number.isNaN(date.getTime())) return '';
  return new Intl.DateTimeFormat('en-US', {
    month: 'long',
    day: 'numeric',
    year: 'numeric',
    timeZone: 'UTC',
  }).format(date);
}

function prettifyName(name) {
  return String(name)
    .replace(/[-_]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/\b[a-z]/g, (letter) => letter.toUpperCase());
}

// ---------------------------------------------------------------------------
// Content and repository metadata

const content = JSON.parse(readText('site/content.json'));
const repo = String(content.repo || '').trim();
if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) {
  throw new Error('site/content.json: "repo" must look like "owner/name".');
}
const [owner, repoName] = repo.split('/');
const repoUrl = `https://github.com/${repo}`;
const siteUrl = (safeExternal(content.siteUrl) || `https://${owner.toLowerCase()}.github.io/${repoName}/`).replace(/\/+$/, '') + '/';

const links = {
  github: repoUrl,
  readme: `${repoUrl}#readme`,
  issues: `${repoUrl}/issues`,
  newBug: `${repoUrl}/issues/new?title=${encodeURIComponent('Bug report: ')}`,
  newFeature: `${repoUrl}/issues/new?title=${encodeURIComponent('Feature request: ')}`,
  contributing: `${repoUrl}/blob/main/CONTRIBUTING.md`,
  releases: `${repoUrl}/releases`,
  license: `${repoUrl}/blob/main/LICENSE`,
};

const sponsorUrl = safeExternal(content.links?.sponsor);

const cargoToml = readText('Cargo.toml');
const versionMatch = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
const appVersion = versionMatch ? versionMatch[1] : '0.0.0';

const headSha = (git(['rev-parse', '--short', 'HEAD']) || '').trim();
const headDate = (git(['log', '-1', '--format=%cI']) || '').trim();
const tagOutput = git(['tag', '--list', 'v*', '--sort=-v:refname']) || '';
const tags = tagOutput
  .split('\n')
  .map((tag) => tag.trim())
  .filter((tag) => /^v\d+\.\d+\.\d+(?:[-+].+)?$/.test(tag));
const latestTag = tags[0] || null;
const previousTag = tags[1] || null;

// ---------------------------------------------------------------------------
// README features

const readme = readText('README.md').replace(/\r\n?/g, '\n');

function parseFeatureSections(markdown) {
  const lines = String(markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  const start = lines.findIndex((line) => /^##\s+Features\s*$/.test(line));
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
    const heading = line.match(/^###\s+(.+?)\s*$/);
    if (heading) {
      if (current) sections.push(current);
      current = { title: heading[1].trim(), lines: [] };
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

function diffFeatureLists(oldList, newList) {
  const normalize = (value) => String(value ?? '').replace(/[ \t]+$/gm, '').trim();
  const oldMap = new Map((oldList || []).map((feature) => [feature.title, normalize(feature.markdown)]));
  const added = [];
  const updated = [];
  for (const feature of newList || []) {
    if (!oldMap.has(feature.title)) {
      added.push(feature.title);
    } else if (oldMap.get(feature.title) !== normalize(feature.markdown)) {
      updated.push(feature.title);
    }
  }
  return { added, updated };
}

function featureListsEqual(oldList, newList) {
  if (!Array.isArray(oldList) || !Array.isArray(newList) || oldList.length !== newList.length) return false;
  const diff = diffFeatureLists(oldList, newList);
  return diff.added.length === 0 && diff.updated.length === 0;
}

const tagFeatureCache = new Map();
function featuresAtTag(tag) {
  if (!tag) return null;
  if (!tagFeatureCache.has(tag)) {
    const text = git(['show', `${tag}:README.md`]);
    tagFeatureCache.set(tag, text === null ? null : parseFeatureSections(text));
  }
  return tagFeatureCache.get(tag);
}

function parseTopLevelSections(markdown) {
  const lines = String(markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  const sections = new Map();
  let current = null;
  for (const line of lines) {
    const heading = line.match(/^##\s+(.+?)\s*$/);
    if (heading) {
      current = heading[1].trim();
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

const readmeSections = parseTopLevelSections(readme);
const nameStory = readmeSections.get('Why the Name Ferrite?') || '';
const swissStory = readmeSections.get('The Swiss Army Knife for Windows 11') || '';
const hasStory = Boolean(nameStory || swissStory);

const currentFeatures = parseFeatureSections(readme);

for (const title of Object.keys(content.features || {})) {
  if (!currentFeatures.some((feature) => feature.title === title)) {
    console.warn(`Warning: site/content.json feature override "${title}" does not match a README heading.`);
  }
}

// Badges describe feature changes, so compare only the feature sections. A
// README edit outside "## Features" must not clear the latest release badges.
const latestTagFeatures = latestTag ? featuresAtTag(latestTag) : null;
const featureContentMatchesLatest = Boolean(latestTag && featureListsEqual(latestTagFeatures, currentFeatures));

const featureBadges = new Map();
let releaseChanges = { added: [], updated: [] };

if (latestTag && previousTag) {
  const before = featuresAtTag(previousTag);
  const after = featuresAtTag(latestTag);
  if (before && after) {
    releaseChanges = diffFeatureLists(before, after);
  }
}

if (latestTag) {
  const baseTag = featureContentMatchesLatest ? previousTag : latestTag;
  const baseFeatures = baseTag ? featuresAtTag(baseTag) : null;
  if (baseFeatures) {
    const diff = diffFeatureLists(baseFeatures, currentFeatures);
    for (const title of diff.added) {
      featureBadges.set(
        title,
        featureContentMatchesLatest
          ? { kind: 'new', label: `New in ${latestTag}`, note: `Added in ${latestTag}` }
          : { kind: 'new', label: 'New', note: 'On main, not yet in a release' },
      );
    }
    if (!featureContentMatchesLatest) {
      for (const title of diff.updated) {
        featureBadges.set(title, {
          kind: 'updated',
          label: 'Updated',
          note: 'On main, not yet in a release',
        });
      }
    }
  }
}

const renderContext = { repoUrl };

const featureCards = currentFeatures.map((feature) => {
  const meta = content.features?.[feature.title] || {};
  const badge = featureBadges.get(feature.title) || null;
  const summary = meta.summary || deriveSummary(feature.markdown) || 'Details are in the project README.';
  const iconName = meta.icon || pickIcon(feature.title);
  return {
    ...feature,
    badge,
    summary,
    iconName,
    readmeUrl: `${repoUrl}/blob/main/README.md#${slugify(feature.title)}`,
    bodyHtml: renderBlocks(feature.markdown, renderContext),
  };
});

// ---------------------------------------------------------------------------
// Screenshots and demo media

function imageSize(buffer) {
  try {
    if (buffer.length >= 24 && buffer.readUInt32BE(0) === 0x89504e47) {
      return { width: buffer.readUInt32BE(16), height: buffer.readUInt32BE(20) };
    }
    if (buffer.length >= 10 && buffer.subarray(0, 3).toString('ascii') === 'GIF') {
      return { width: buffer.readUInt16LE(6), height: buffer.readUInt16LE(8) };
    }
    if (buffer.length >= 4 && buffer[0] === 0xff && buffer[1] === 0xd8) {
      let offset = 2;
      while (offset + 9 < buffer.length) {
        if (buffer[offset] !== 0xff) {
          offset++;
          continue;
        }
        const marker = buffer[offset + 1];
        const length = buffer.readUInt16BE(offset + 2);
        if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
          return { width: buffer.readUInt16BE(offset + 7), height: buffer.readUInt16BE(offset + 5) };
        }
        offset += 2 + length;
      }
    }
    if (
      buffer.length >= 30 &&
      buffer.subarray(0, 4).toString('ascii') === 'RIFF' &&
      buffer.subarray(8, 12).toString('ascii') === 'WEBP'
    ) {
      const chunk = buffer.subarray(12, 16).toString('ascii');
      if (chunk === 'VP8X') {
        return { width: 1 + buffer.readUIntLE(24, 3), height: 1 + buffer.readUIntLE(27, 3) };
      }
      if (chunk === 'VP8 ') {
        return { width: buffer.readUInt16LE(26) & 0x3fff, height: buffer.readUInt16LE(28) & 0x3fff };
      }
    }
  } catch {
    // Unknown or truncated header; the browser will size the image itself.
  }
  return null;
}

const screenshotsDir = path.join(root, 'docs', 'screenshots');
const screenshotFiles = fs.existsSync(screenshotsDir)
  ? fs
      .readdirSync(screenshotsDir, { withFileTypes: true })
      .filter((entry) => entry.isFile() && IMAGE_EXTS.has(path.extname(entry.name).toLowerCase()))
      .map((entry) => entry.name)
  : [];
const screenshotOrder = Array.isArray(content.screenshotsOrder) ? content.screenshotsOrder : [];
const sortedScreenshotFiles = [...screenshotFiles].sort((a, b) => {
  const keyA = path.parse(a).name;
  const keyB = path.parse(b).name;
  const indexA = screenshotOrder.indexOf(keyA);
  const indexB = screenshotOrder.indexOf(keyB);
  if (indexA !== -1 && indexB !== -1) return indexA - indexB;
  if (indexA !== -1) return -1;
  if (indexB !== -1) return 1;
  return keyA.localeCompare(keyB);
});

const screenshots = sortedScreenshotFiles.map((file) => {
  const key = path.parse(file).name;
  const meta = content.screenshots?.[key] || {};
  const buffer = fs.readFileSync(path.join(screenshotsDir, file));
  const size = imageSize(buffer);
  const ext = path.extname(file).toLowerCase();
  return {
    file,
    buffer,
    key,
    title: meta.title || prettifyName(key),
    caption: meta.caption || '',
    src: `screenshots/${encodeURIComponent(file)}`,
    kind: ext.slice(1).toUpperCase(),
    isGif: ext === '.gif',
    width: size?.width || null,
    height: size?.height || null,
  };
});

function walkFiles(dir) {
  if (!fs.existsSync(dir)) return [];
  const files = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      files.push(...walkFiles(full));
    } else if (entry.isFile()) {
      files.push(full);
    }
  }
  return files;
}

const mediaDir = path.join(root, 'site', 'media');
const mediaItems = walkFiles(mediaDir)
  .map((absolute) => ({
    absolute,
    relative: path.relative(mediaDir, absolute).split(path.sep).join('/'),
  }))
  .filter(({ relative }) => {
    const ext = path.extname(relative).toLowerCase();
    return IMAGE_EXTS.has(ext) || VIDEO_EXTS.has(ext);
  })
  .sort((a, b) => a.relative.localeCompare(b.relative))
  .map(({ absolute, relative }) => {
    const ext = path.extname(relative).toLowerCase();
    const isVideo = VIDEO_EXTS.has(ext);
    const key = path.parse(relative).name;
    const meta = content.media?.[relative] || content.media?.[key] || {};
    const buffer = isVideo ? null : fs.readFileSync(absolute);
    const size = buffer ? imageSize(buffer) : null;
    const encoded = relative.split('/').map(encodeURIComponent).join('/');
    return {
      absolute,
      relative,
      src: `media/${encoded}`,
      title: meta.title || prettifyName(key),
      caption: meta.caption || '',
      kind: ext.slice(1).toUpperCase(),
      isVideo,
      isGif: ext === '.gif',
      width: size?.width || null,
      height: size?.height || null,
    };
  });

// ---------------------------------------------------------------------------
// GitHub Releases

async function fetchReleases() {
  const apiBase = (process.env.GITHUB_API_URL || 'https://api.github.com').replace(/\/+$/, '');
  const token = process.env.GH_TOKEN || process.env.GITHUB_TOKEN || '';
  const headers = {
    'User-Agent': 'ferrite-website-builder',
    Accept: 'application/vnd.github+json',
  };
  if (token) headers.Authorization = `Bearer ${token}`;
  try {
    const response = await fetch(`${apiBase}/repos/${repo}/releases?per_page=20`, {
      headers,
      signal: AbortSignal.timeout(10000),
    });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const data = await response.json();
    if (!Array.isArray(data)) throw new Error('unexpected response');
    return data
      .filter((release) => !release.draft)
      .map((release) => ({
        tag: String(release.tag_name || ''),
        name: String(release.name || release.tag_name || ''),
        url: safeExternal(release.html_url),
        publishedAt: release.published_at || null,
        body: typeof release.body === 'string' ? release.body : '',
        prerelease: Boolean(release.prerelease),
        assets: Array.isArray(release.assets)
          ? release.assets
              .map((asset) => ({
                name: String(asset.name || ''),
                size: Number(asset.size) || 0,
                url: safeExternal(asset.browser_download_url),
              }))
              .filter((asset) => asset.url)
          : [],
      }))
      .filter((release) => release.tag);
  } catch (error) {
    console.warn(`Warning: could not load GitHub Releases (${error.message}). Using local release data.`);
    return null;
  }
}

const releases = await fetchReleases();
const stableReleases = Array.isArray(releases) ? releases.filter((release) => !release.prerelease) : [];
const apiLatest = stableReleases[0] || (Array.isArray(releases) ? releases[0] : null) || null;

const fallbackTag = latestTag || `v${appVersion}`;
const releaseTag = apiLatest?.tag || fallbackTag;
const releaseName = apiLatest?.name || `Ferrite ${releaseTag}`;
const releaseUrl = apiLatest?.url || links.releases;
const exeAsset = apiLatest?.assets?.find((asset) => asset.name === 'ferrite.exe') || apiLatest?.assets?.[0] || null;
const downloadUrl = exeAsset?.url || (apiLatest ? apiLatest.url : `${repoUrl}/releases/latest`);
const assetSize = exeAsset?.size || 0;
let releaseDate = apiLatest?.publishedAt ? formatDate(apiLatest.publishedAt) : '';
if (!releaseDate && latestTag) {
  const tagDate = (git(['log', '-1', '--format=%cI', latestTag]) || '').trim();
  if (tagDate) releaseDate = formatDate(tagDate);
}
const releaseBody = apiLatest?.body || '';

const sourceVersion = latestTag || `v${appVersion}`;
const aheadOfRelease = Boolean(
  apiLatest && (`v${appVersion}` !== apiLatest.tag || (latestTag && latestTag !== apiLatest.tag)),
);
const aheadLabel = sourceVersion !== apiLatest?.tag ? sourceVersion : `v${appVersion}`;

const releaseHistory = Array.isArray(releases)
  ? releases.filter((release) => release.tag !== apiLatest?.tag).slice(0, 5)
  : [];

// ---------------------------------------------------------------------------
// PNG encoding for the app mark (assets/ferrite-mark-128.rgba)

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(buffer) {
  let crc = 0xffffffff;
  for (let i = 0; i < buffer.length; i++) crc = CRC_TABLE[(crc ^ buffer[i]) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const out = Buffer.alloc(12 + data.length);
  out.writeUInt32BE(data.length, 0);
  out.write(type, 4, 'ascii');
  data.copy(out, 8);
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
  return out;
}

function encodePng(width, height, rgba) {
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const stride = width * 4 + 1;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    raw[y * stride] = 0;
    rgba.copy(raw, y * stride + 1, y * width * 4, (y + 1) * width * 4);
  }
  const idat = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([
    signature,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

function readMarkPng(side) {
  try {
    const raw = fs.readFileSync(path.join(root, 'assets', `ferrite-mark-${side}.rgba`));
    if (raw.length !== side * side * 4) {
      console.warn(`Warning: assets/ferrite-mark-${side}.rgba is not ${side}x${side} RGBA. Skipping.`);
      return null;
    }
    return encodePng(side, side, raw);
  } catch (error) {
    console.warn(`Warning: could not read the app mark (${error.message}). Skipping.`);
    return null;
  }
}

const markLargePng = readMarkPng(128);
const markSmallPng = readMarkPng(64);
const faviconPng = markSmallPng || markLargePng;

// ---------------------------------------------------------------------------
// HTML fragments

function itemAlt(item) {
  if (item.caption) return `${item.title}: ${item.caption}`;
  const noun = item.isVideo || item.isGif ? 'Ferrite demo' : 'Ferrite screenshot';
  return `${item.title}: ${noun}`;
}

function galleryButton(item, group = 'gallery') {
  const sizeAttrs = item.width && item.height ? ` width="${item.width}" height="${item.height}"` : '';
  return `<button class="shot" type="button" data-gallery="${escapeHtml(group)}" data-full="${escapeHtml(item.src)}" data-title="${escapeHtml(item.title)}" data-caption="${escapeHtml(item.caption)}" data-kind="${escapeHtml(item.kind)}" aria-label="View ${escapeHtml(item.kind)}: ${escapeHtml(item.title)}">
  <span class="shot-media">
    <img src="${escapeHtml(item.src)}" alt="${escapeHtml(itemAlt(item))}"${sizeAttrs} loading="lazy" decoding="async">
    <span class="shot-kind">${escapeHtml(item.kind)}</span>
    <span class="shot-zoom" aria-hidden="true">${icon('image')}</span>
  </span>
  <span class="shot-meta">
    <span class="shot-title">${escapeHtml(item.title)}</span>
    ${item.caption ? `<span class="shot-caption">${escapeHtml(item.caption)}</span>` : ''}
  </span>
</button>`;
}

function videoFigure(item) {
  return `<figure class="video-card">
  <video controls muted loop playsinline preload="metadata" src="${escapeHtml(item.src)}" aria-label="${escapeHtml(item.title)}"></video>
  <figcaption>
    <strong>${escapeHtml(item.title)}</strong>
    ${item.caption ? `<span>${escapeHtml(item.caption)}</span>` : ''}
  </figcaption>
</figure>`;
}

function featureCardHtml(feature) {
  const badge = feature.badge
    ? `<span class="badge badge-${escapeHtml(feature.badge.kind)}" title="${escapeHtml(feature.badge.note || feature.badge.label)}">${escapeHtml(feature.badge.label)}</span>`
    : '';
  return `<article class="feature-card reveal" id="feature-${escapeHtml(feature.id)}">
  <div class="feature-top">
    <span class="feature-icon" aria-hidden="true">${icon(feature.iconName)}</span>
    <h3>${escapeHtml(feature.title)}</h3>
    ${badge}
  </div>
  <p class="feature-summary">${escapeHtml(feature.summary)}</p>
  <div class="feature-foot">
    <details class="feature-details">
      <summary><span>Show details</span>${icon('chevron-down')}</summary>
      <div class="feature-body" tabindex="0" role="region" aria-label="${escapeHtml(feature.title)} details">${feature.bodyHtml}</div>
      <p class="feature-source"><a href="${escapeHtml(feature.readmeUrl)}" target="_blank" rel="noopener noreferrer">Read this section in the README ${icon('external')}</a></p>
    </details>
    <a class="feature-link" href="${escapeHtml(feature.readmeUrl)}" target="_blank" rel="noopener noreferrer" aria-label="Open ${escapeHtml(feature.title)} in the README on GitHub" title="Open in README on GitHub">${icon('arrow-up-right')}</a>
  </div>
</article>`;
}

function changeGroupHtml(title, items, kind) {
  if (!items.length) return '';
  return `<div class="change-group">
    <h4 class="change-title"><span class="change-dot change-dot--${kind}" aria-hidden="true"></span>${escapeHtml(title)}</h4>
    <ul class="chip-list chip-list--${kind}">${items.map((item) => `<li>${escapeHtml(item)}</li>`).join('')}</ul>
  </div>`;
}

const heroShot = screenshots.find((shot) => shot.key === 'overview') || screenshots[0] || null;
const galleryMedia = mediaItems.filter((item) => !item.isVideo);
const videoMedia = mediaItems.filter((item) => item.isVideo);
const hasMedia = mediaItems.length > 0;
const hasScreenshotsSection = screenshots.length > 0 || hasMedia;

const heroVisual = heroShot
  ? `<div class="hero-visual">
      <div class="hero-glow" aria-hidden="true"></div>
      <figure class="screen-frame">
        <img src="${escapeHtml(heroShot.src)}" alt="${escapeHtml(itemAlt(heroShot))}"${heroShot.width && heroShot.height ? ` width="${heroShot.width}" height="${heroShot.height}"` : ''} fetchpriority="high" decoding="async">
      </figure>
      ${featureCards.length ? `<div class="hero-chip hero-chip--count">${icon('sparkles')}<span><strong>${featureCards.length} sections</strong>, one small window</span></div>` : ''}
      <div class="hero-chip hero-chip--local">${icon('shield')}<span><strong>Stays on your PC</strong> · no telemetry</span></div>
    </div>`
  : '';

const heroSizeMeta = assetSize ? `${formatBytes(assetSize)} · ` : '';
const heroReleaseLink = apiLatest
  ? `<a href="${escapeHtml(apiLatest.url)}" target="_blank" rel="noopener noreferrer">Release notes ${icon('external')}</a>`
  : `<a href="${escapeHtml(links.releases)}" target="_blank" rel="noopener noreferrer">All releases ${icon('external')}</a>`;

const statsSection = `<section class="stats" aria-label="Ferrite quick facts">
  <div class="container">
    <dl class="stat-grid">
      ${featureCards.length ? `<div class="stat"><dt>${featureCards.length}</dt><dd>feature sections listed below</dd></div>` : ''}
      <div class="stat"><dt>1</dt><dd>portable .exe, nothing to install</dd></div>
      <div class="stat"><dt>0</dt><dd>ads, trackers, or background services</dd></div>
      <div class="stat"><dt>GPL-3.0</dt><dd>free and open source</dd></div>
    </dl>
  </div>
</section>`;

function storyCardHtml(title, markdown, iconName) {
  return `<article class="story-card reveal">
  <div class="feature-top">
    <span class="feature-icon" aria-hidden="true">${icon(iconName)}</span>
    <h3>${escapeHtml(title)}</h3>
  </div>
  <div class="md">${renderBlocks(markdown, renderContext)}</div>
</article>`;
}

const storySection = hasStory
  ? `<section class="section" id="about" aria-labelledby="about-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">About Ferrite</p>
      <h2 id="about-title">Why it is called Ferrite</h2>
      <p class="section-lead">Where the name comes from, and the pile of Windows chores this app is meant to replace.</p>
    </div>
    <div class="story-grid">
      ${nameStory ? storyCardHtml('Why the Name Ferrite?', nameStory, 'zap') : ''}
      ${swissStory ? storyCardHtml('The Swiss Army Knife for Windows 11', swissStory, 'wrench') : ''}
    </div>
  </div>
</section>`
  : '';

const featuresSection = featureCards.length
  ? `<section class="section" id="features" aria-labelledby="features-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Features</p>
      <h2 id="features-title">What Ferrite can do</h2>
      <p class="section-lead">This list comes straight from the README every time the site rebuilds, so new tools and changes show up here with each release.</p>
    </div>
    <div class="feature-grid">
      ${featureCards.map(featureCardHtml).join('\n')}
    </div>
    <p class="section-foot">${icon('book')} Need the full details? <a href="${escapeHtml(links.readme)}" target="_blank" rel="noopener noreferrer">Read the README on GitHub ${icon('external')}</a></p>
  </div>
</section>`
  : '';

const mediaBlock = hasMedia
  ? `<div class="media-block">
      <h3 class="subhead">${icon('video')} In action</h3>
      <div class="media-grid">
        ${galleryMedia.map((item) => galleryButton(item, 'media')).join('\n')}
        ${videoMedia.map(videoFigure).join('\n')}
      </div>
    </div>`
  : '';

const screenshotsSection = hasScreenshotsSection
  ? `<section class="section section-alt" id="screenshots" aria-labelledby="screenshots-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">${screenshots.length ? 'Screenshots' : 'Media'}</p>
      <h2 id="screenshots-title">${screenshots.length ? 'See Ferrite on Windows 11' : 'See Ferrite in action'}</h2>
      <p class="section-lead">Real screenshots and short clips from the app. New images added to the repo show up here on the next update.</p>
    </div>
    ${mediaBlock}
    ${screenshots.length ? `<div class="shot-grid">${screenshots.map((shot) => galleryButton(shot, 'screenshots')).join('\n')}</div>` : ''}
    ${screenshots.length ? `<p class="section-note">${icon('info')}<span>Screenshots come from a test Windows 11 session. The user folder path on the Cleaner page is blurred, and no personal details are shown.</span></p>` : ''}
  </div>
</section>`
  : '';

const releaseChangesHtml =
  releaseChanges.added.length || releaseChanges.updated.length
    ? `<div class="release-changes">
        ${changeGroupHtml(`New in ${latestTag}`, releaseChanges.added, 'new')}
        ${changeGroupHtml(`Updated in ${latestTag}`, releaseChanges.updated, 'updated')}
      </div>`
    : '';

const releaseNotesHtml = releaseBody.trim()
  ? `<div class="release-notes">
      <h4 class="minihead">${icon('book')} Release notes</h4>
      <div class="md">${renderBlocks(releaseBody, renderContext)}</div>
    </div>`
  : '';

const releaseHistoryHtml = releaseHistory.length
  ? `<aside class="release-history reveal" aria-label="Release history">
      <h3 class="subhead">${icon('star')} Release history</h3>
      <ol class="history-list">
        ${releaseHistory
          .map(
            (release) => `<li><a class="history-item" href="${escapeHtml(release.url || links.releases)}" target="_blank" rel="noopener noreferrer">
          <span class="history-tag">${escapeHtml(release.tag)}</span>
          <span class="history-body"><strong>${escapeHtml(release.name || release.tag)}</strong>${release.publishedAt ? `<time datetime="${escapeHtml(release.publishedAt)}">${escapeHtml(formatDate(release.publishedAt))}</time>` : ''}</span>
          ${icon('arrow-up-right')}
        </a></li>`,
          )
          .join('\n')}
      </ol>
      <p class="history-note">${icon('info')} Every build stays on the <a href="${escapeHtml(links.releases)}" target="_blank" rel="noopener noreferrer">Releases page</a>.</p>
    </aside>`
  : '';

const downloadSection = `<section class="section" id="download" aria-labelledby="download-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Download &amp; what's new</p>
      <h2 id="download-title">Get the latest Ferrite</h2>
      <p class="section-lead">The version, download link, and release notes come from GitHub. This page rebuilds when a new release goes out.</p>
    </div>
    <div class="release-layout${releaseHistoryHtml ? '' : ' release-layout--solo'}">
      <article class="release-card reveal">
        <div class="release-head">
          <div>
            <p class="release-kicker">Latest release</p>
            <h3>${escapeHtml(releaseName)}</h3>
          </div>
          <div class="release-tags">
            <span class="pill pill-accent">${escapeHtml(releaseTag)}</span>
            ${releaseDate ? `<span class="pill">${escapeHtml(releaseDate)}</span>` : ''}
          </div>
        </div>
        ${aheadOfRelease ? `<p class="release-next">${icon('info')}<span><code>main</code> is already at <strong>${escapeHtml(aheadLabel)}</strong>. That release is not out yet.</span></p>` : ''}
        ${releaseChangesHtml}
        <div class="download-row">
          <a class="btn btn-primary btn-lg" href="${escapeHtml(downloadUrl)}">${icon('download')}<span>Download ferrite.exe</span></a>
          <div class="download-side">
            <span class="download-meta">${assetSize ? `${escapeHtml(formatBytes(assetSize))} · ` : ''}Windows 11 x64 · portable .exe</span>
            <span class="download-links"><a href="${escapeHtml(releaseUrl)}" target="_blank" rel="noopener noreferrer">Release on GitHub ${icon('external')}</a><span class="dot-sep">·</span><a href="${escapeHtml(links.releases)}" target="_blank" rel="noopener noreferrer">All releases</a></span>
          </div>
        </div>
        ${releaseNotesHtml}
        <ul class="req-list">
          <li>${icon('check')}<span>Windows 11 (64-bit). Windows 10 22H2 should also work.</span></li>
          <li>${icon('check')}<span>One portable .exe. No installer, no background service, no telemetry.</span></li>
          <li>${icon('check')}<span>Opens as a standard user. Admin tasks use the normal Windows UAC prompt.</span></li>
          <li>${icon('check')}<span>Reports and logs stay on your PC in <code>%LOCALAPPDATA%\\Ferrite\\reports</code>.</span></li>
        </ul>
      </article>
      ${releaseHistoryHtml}
    </div>
  </div>
</section>`;

const actionCards = [
  {
    href: links.newBug,
    iconName: 'bug',
    title: 'Report a bug',
    text: 'Tell us what went wrong, how to reproduce it, and which Windows build you use.',
  },
  {
    href: links.newFeature,
    iconName: 'lightbulb',
    title: 'Suggest a feature',
    text: 'Have an idea or a tool you want to see in Ferrite? Open an issue and describe it.',
  },
  {
    href: links.contributing,
    iconName: 'book',
    title: 'Contributing guide',
    text: 'How to build, test, and send a pull request that fits the project.',
  },
  {
    href: links.issues,
    iconName: 'activity',
    title: 'Browse open issues',
    text: 'Pick an issue, share a workaround, or help sort new reports.',
  },
];

const sponsorCard = sponsorUrl
  ? `<aside class="sponsor-card reveal">
      <div class="sponsor-glow" aria-hidden="true"></div>
      <p class="eyebrow">Support the project</p>
      <h3>Sponsor Ferrite</h3>
      <p>Ferrite has no ads, paid tiers, or telemetry. If it saves you some time, you can chip in through GitHub Sponsors.</p>
      <a class="btn btn-primary btn-lg" href="${escapeHtml(sponsorUrl)}" target="_blank" rel="noopener noreferrer">${icon('heart')}<span>Sponsor @${escapeHtml(owner)}</span></a>
      <p class="sponsor-alt">Can't donate? <a href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer">Star the repository</a> or pass Ferrite on to a friend who fixes PCs.</p>
    </aside>`
  : '';

const contributeSection = `<section class="section section-alt" id="contribute" aria-labelledby="contribute-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Get involved</p>
      <h2 id="contribute-title">Help keep Ferrite sharp</h2>
      <p class="section-lead">Ferrite is free software under GPL-3.0. Bug reports, ideas, code, and help spreading the word all count.</p>
    </div>
    <div class="contribute-grid${sponsorCard ? '' : ' contribute-grid--solo'}">
      <div class="action-grid">
        ${actionCards
          .map(
            (action) => `<a class="action-card reveal" href="${escapeHtml(action.href)}" target="_blank" rel="noopener noreferrer">
          <span class="action-icon" aria-hidden="true">${icon(action.iconName)}</span>
          <span class="action-body"><strong>${escapeHtml(action.title)}</strong><span>${escapeHtml(action.text)}</span></span>
          ${icon('arrow-up-right', 'action-arrow')}
        </a>`,
          )
          .join('\n')}
      </div>
      ${sponsorCard}
    </div>
    <div class="build-strip reveal">
      <div class="build-copy">
        <h3 class="subhead">${icon('terminal')} Build from source</h3>
        <p>You need Rust stable 1.80 or newer, the MSVC toolchain, and the Visual Studio 2022 C++ build tools. Read the <a href="${escapeHtml(links.contributing)}" target="_blank" rel="noopener noreferrer">contributing guide</a> before you send a change.</p>
      </div>
      <div class="code-box">
        <div class="code-head"><span>PowerShell</span><button class="copy-btn" type="button" data-copy="#build-command">${icon('copy')}<span class="copy-label">Copy</span></button></div>
        <pre><code id="build-command">git clone ${escapeHtml(repoUrl)}.git
cd ${escapeHtml(repoName)}
cargo build --release
.\\target\\release\\ferrite.exe</code></pre>
      </div>
    </div>
  </div>
</section>`;

const updatedDate = formatDate(headDate || new Date().toISOString());
const year = (headDate ? new Date(headDate) : new Date()).getUTCFullYear();
const ogImageUrl = `${siteUrl}assets/ferrite-logo.png`;

const jsonLd = JSON.stringify({
  '@context': 'https://schema.org',
  '@type': 'SoftwareApplication',
  name: 'Ferrite',
  description:
    'A free Rust toolkit for Windows 11: DISM and SFC repairs, safe cleanup, process checks with VirusTotal, disk health, and a Speedtest.net test in one small .exe.',
  operatingSystem: 'Windows 11',
  applicationCategory: 'UtilitiesApplication',
  softwareVersion: appVersion,
  url: siteUrl,
  downloadUrl,
  license: 'https://www.gnu.org/licenses/gpl-3.0.html',
  image: ogImageUrl,
  offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' },
}).replace(/</g, '\\u003c');

const title = 'Ferrite';
const tagline = 'The Swiss Army knife for Windows 11.';
const description =
  'Ferrite is a free Rust toolkit for Windows 11 with DISM and SFC repairs, safe cleanup, process checks with VirusTotal, disk health, and a Speedtest.net test in one small .exe.';

const html = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(title)} - ${escapeHtml(tagline)}</title>
  <meta name="description" content="${escapeHtml(description)}">
  <meta name="color-scheme" content="dark light">
  <meta name="theme-color" content="#0a0d12" media="(prefers-color-scheme: dark)">
  <meta name="theme-color" content="#f5f6f8" media="(prefers-color-scheme: light)">
  <link rel="canonical" href="${escapeHtml(siteUrl)}">
  <meta property="og:type" content="website">
  <meta property="og:site_name" content="Ferrite">
  <meta property="og:title" content="${escapeHtml(`${title} - ${tagline}`)}">
  <meta property="og:description" content="${escapeHtml(description)}">
  <meta property="og:url" content="${escapeHtml(siteUrl)}">
  <meta property="og:image" content="${escapeHtml(ogImageUrl)}">
  <meta property="og:image:width" content="1120">
  <meta property="og:image:height" content="630">
  <meta property="og:image:alt" content="Ferrite logo">
  <meta name="twitter:card" content="summary_large_image">
  <meta name="twitter:title" content="${escapeHtml(`${title} - ${tagline}`)}">
  <meta name="twitter:description" content="${escapeHtml(description)}">
  <meta name="twitter:image" content="${escapeHtml(ogImageUrl)}">
  ${faviconPng ? '<link rel="icon" type="image/png" href="favicon.png">' : ''}
  ${markLargePng ? '<link rel="apple-touch-icon" href="assets/mark-128.png">' : ''}
  <link rel="stylesheet" href="styles.css">
  <script>/* Theme preference before first paint; falls back to the system theme. */(function(){try{var t=localStorage.getItem('ferrite-theme');if(t==='light'||t==='dark')document.documentElement.dataset.theme=t;}catch(e){}})();</script>
  <script type="application/ld+json">${jsonLd}</script>
  <script src="app.js" defer></script>
</head>
<body id="top">
  <a class="skip-link" href="#main">Skip to content</a>

  <header class="site-header">
    <div class="container header-inner">
      <a class="brand" href="#top" aria-label="Ferrite home">
        <img src="assets/mark-128.png" alt="" width="32" height="32">
        <span class="brand-name">Ferrite</span>
      </a>
      <nav class="site-nav" id="site-nav" aria-label="Primary">
        ${hasStory ? '<a href="#about">About</a>' : ''}
        ${featureCards.length ? '<a href="#features">Features</a>' : ''}
        ${hasScreenshotsSection ? '<a href="#screenshots">Screenshots</a>' : ''}
        <a href="#download">What&rsquo;s new</a>
        <a href="#contribute">Contribute</a>
        <a class="nav-ext" href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer" aria-label="Ferrite on GitHub">${icon('github')}</a>
      </nav>
      <div class="header-actions">
        <button class="icon-btn theme-toggle" type="button" aria-label="Switch color theme" title="Switch color theme">
          <span class="theme-icon theme-icon--sun">${icon('sun')}</span>
          <span class="theme-icon theme-icon--moon">${icon('moon')}</span>
        </button>
        <a class="btn btn-primary btn-sm header-download" href="${escapeHtml(downloadUrl)}" aria-label="Download Ferrite">${icon('download')}<span>Download</span></a>
        <button class="icon-btn nav-toggle" type="button" aria-label="Open menu" aria-controls="site-nav" aria-expanded="false">
          <span class="nav-open">${icon('menu')}</span>
          <span class="nav-close">${icon('close')}</span>
        </button>
      </div>
    </div>
  </header>

  <main id="main">
    <section class="hero" aria-labelledby="hero-title">
      <div class="hero-backdrop" aria-hidden="true"></div>
      <div class="container hero-grid${heroShot ? '' : ' hero-grid--solo'}">
        <div class="hero-copy">
          <p class="eyebrow eyebrow-pill"><span class="pulse" aria-hidden="true"></span>Free and open source · Windows 11</p>
          <h1 id="hero-title">The Swiss Army knife for <span class="grad">Windows 11.</span></h1>
          <p class="lead">Ferrite is a small Rust app that puts Windows repairs, cleanup, security checks, disk tools, and app management in one place. No installer, no background service, and no telemetry.</p>
          <div class="hero-cta">
            <a class="btn btn-primary btn-lg" href="${escapeHtml(downloadUrl)}">${icon('download')}<span>Download ferrite.exe</span></a>
            <a class="btn btn-ghost btn-lg" href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer">${icon('github')}<span>View on GitHub</span></a>
          </div>
          <p class="hero-meta"><span class="version-tag">${escapeHtml(releaseTag)}</span><span class="dot-sep">·</span><span>${heroSizeMeta}Windows 11 x64</span><span class="dot-sep">·</span>${heroReleaseLink}</p>
          <ul class="hero-points" aria-label="Highlights">
            <li>${icon('check')}One portable .exe</li>
            <li>${icon('check')}No installer or background service</li>
            <li>${icon('check')}No ads, trackers, or telemetry</li>
          </ul>
        </div>
        ${heroVisual}
      </div>
    </section>

    ${statsSection}

    ${storySection}

    ${featuresSection}

    ${screenshotsSection}

    ${downloadSection}

    ${contributeSection}
  </main>

  <footer class="site-footer">
    <div class="container footer-grid">
      <div class="footer-brand">
        <a class="brand" href="#top" aria-label="Back to top">
          <img src="assets/mark-128.png" alt="" width="32" height="32">
          <span class="brand-name">Ferrite</span>
        </a>
        <p>${escapeHtml(tagline)} Written in Rust, shipped as one .exe, with no telemetry.</p>
      </div>
      <nav class="footer-col" aria-label="Product">
        <h3>Product</h3>
        ${hasStory ? '<a href="#about">About</a>' : ''}
        ${featureCards.length ? '<a href="#features">Features</a>' : ''}
        ${hasScreenshotsSection ? '<a href="#screenshots">Screenshots</a>' : ''}
        <a href="#download">Download</a>
        <a href="${escapeHtml(links.releases)}" target="_blank" rel="noopener noreferrer">Releases</a>
      </nav>
      <nav class="footer-col" aria-label="Project">
        <h3>Project</h3>
        <a href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer">GitHub</a>
        <a href="${escapeHtml(links.contributing)}" target="_blank" rel="noopener noreferrer">Contributing</a>
        <a href="${escapeHtml(links.issues)}" target="_blank" rel="noopener noreferrer">Issues</a>
        ${sponsorUrl ? `<a href="${escapeHtml(sponsorUrl)}" target="_blank" rel="noopener noreferrer">Sponsor</a>` : ''}
        <a href="${escapeHtml(links.license)}" target="_blank" rel="noopener noreferrer">GPL-3.0 license</a>
      </nav>
    </div>
    <div class="container footer-bottom">
      <p>© ${year} Ferrite contributors · Licensed under GPL-3.0-or-later</p>
      <p>No trackers, no analytics, no cookies. Updated ${escapeHtml(updatedDate)} · v${escapeHtml(appVersion)}${headSha ? ` · ${escapeHtml(headSha)}` : ''}</p>
    </div>
  </footer>

  <dialog class="lightbox" id="lightbox" aria-label="Image viewer">
    <div class="lightbox-panel">
      <button class="lightbox-close" type="button" aria-label="Close viewer" data-close>${icon('close')}</button>
      <button class="lightbox-nav lightbox-prev" type="button" aria-label="Previous image" data-prev>${icon('arrow-left')}</button>
      <figure class="lightbox-figure">
        <img id="lightbox-img" alt="">
        <figcaption>
          <strong id="lightbox-title"></strong>
          <span id="lightbox-caption"></span>
          <span id="lightbox-count" class="lightbox-count"></span>
        </figcaption>
      </figure>
      <button class="lightbox-nav lightbox-next" type="button" aria-label="Next image" data-next>${icon('arrow-right')}</button>
    </div>
  </dialog>
</body>
</html>
`;

// ---------------------------------------------------------------------------
// Write output

fs.rmSync(outDir, { recursive: true, force: true });
fs.mkdirSync(path.join(outDir, 'assets'), { recursive: true });
fs.mkdirSync(path.join(outDir, 'screenshots'), { recursive: true });
fs.mkdirSync(path.join(outDir, 'media'), { recursive: true });

fs.writeFileSync(path.join(outDir, 'index.html'), html, 'utf8');
fs.cpSync(path.join(here, 'static'), outDir, { recursive: true });

for (const shot of screenshots) {
  fs.writeFileSync(path.join(outDir, 'screenshots', shot.file), shot.buffer);
}

for (const item of mediaItems) {
  const destination = path.join(outDir, 'media', ...item.relative.split('/'));
  fs.mkdirSync(path.dirname(destination), { recursive: true });
  fs.copyFileSync(item.absolute, destination);
}

if (markLargePng) {
  fs.writeFileSync(path.join(outDir, 'assets', 'mark-128.png'), markLargePng);
}
if (faviconPng) {
  fs.writeFileSync(path.join(outDir, 'favicon.png'), faviconPng);
}

const logoPath = path.join(root, 'assets', 'ferrite-logo.png');
if (fs.existsSync(logoPath)) {
  fs.copyFileSync(logoPath, path.join(outDir, 'assets', 'ferrite-logo.png'));
}

// ---------------------------------------------------------------------------
// Summary

const newCount = [...featureBadges.values()].filter((badge) => badge.kind === 'new').length;
const updatedCount = [...featureBadges.values()].filter((badge) => badge.kind === 'updated').length;
const badgeSummary = latestTag
  ? featureContentMatchesLatest
    ? ` (${newCount} new in ${latestTag})`
    : ` (${newCount} new, ${updatedCount} updated on main since ${latestTag})`
  : '';
console.log(`Built _site/index.html for Ferrite v${appVersion}`);
console.log(`  features: ${featureCards.length}${badgeSummary}, screenshots: ${screenshots.length}, media: ${mediaItems.length}`);
console.log(
  `  release: ${releaseTag}${apiLatest ? ' (from GitHub Releases)' : ' (local fallback)'}` +
    (releaseChanges.added.length || releaseChanges.updated.length
      ? `, ${releaseChanges.added.length} added / ${releaseChanges.updated.length} updated features in ${latestTag}`
      : ''),
);
