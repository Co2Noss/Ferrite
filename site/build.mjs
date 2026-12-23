#!/usr/bin/env node
// Builds the static Ferrite website into _site/.
//
// Inputs:
//   Cargo.toml              package version
//   README.md               About sections and feature list under the Features heading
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
import { parseFeatureSections, parseTopLevelSections } from './lib/readme.mjs';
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
// README edit outside the Features section must not clear the latest release badges.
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

// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// Interactive browser preview (sample data only; behavior lives in static/demo.js)

function demoSizeLabel(mb) {
  return mb >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${Math.round(mb)} MB`;
}

function demoSwitchHtml(group, item) {
  return `<div class="demo-row">
  <span class="demo-row-copy"><strong>${escapeHtml(item.name)}</strong><span>${escapeHtml(item.detail)}</span></span>
  <button class="demo-switch" type="button" role="switch" aria-checked="${item.defaultOn ? 'true' : 'false'}" aria-label="${escapeHtml(item.name)}" data-demo-switch="${escapeHtml(group)}" data-demo-key="${escapeHtml(item.key)}"${item.impact !== undefined ? ` data-demo-impact="${item.impact}"` : ''} data-demo-default="${item.defaultOn ? 'on' : 'off'}">
    <span class="demo-switch-track" aria-hidden="true"><span class="demo-switch-thumb"></span></span>
    <span class="demo-switch-label" aria-hidden="true">${item.defaultOn ? 'On' : 'Off'}</span>
  </button>
</div>`;
}

const demoCleanItems = [
  { key: 'user-temp', name: 'User Temp', detail: 'Temporary files created by your apps and Windows.', mb: 412, defaultOn: true },
  { key: 'windows-temp', name: 'Windows Temp', detail: 'System-wide temporary files in the Windows Temp folder. Requires Administrator.', mb: 1106, defaultOn: true },
  { key: 'windows-update-cache', name: 'Windows Update Cache', detail: 'Downloaded Windows Update files in the SoftwareDistribution Download folder. Requires Administrator.', mb: 2662, defaultOn: false },
  { key: 'prefetch', name: 'Prefetch', detail: 'Windows startup and application prefetch data. Requires Administrator.', mb: 96, defaultOn: false },
  { key: 'shader-cache', name: 'DirectX / GPU Shader Cache', detail: 'Compiled DirectX / GPU shader cache for the current user (D3DSCache).', mb: 188, defaultOn: false },
];
const demoCleanDefaultTotal = demoCleanItems
  .filter((item) => item.defaultOn)
  .reduce((sum, item) => sum + item.mb, 0);
const demoCleanRows = demoCleanItems
  .map(
    (item) => `<label class="demo-row demo-check-row" data-demo-clean data-demo-key="${escapeHtml(item.key)}" data-demo-mb="${item.mb}">
  <input class="demo-check-input" type="checkbox"${item.defaultOn ? ' checked' : ''}>
  <span class="demo-check-box" aria-hidden="true">${icon('check')}</span>
  <span class="demo-row-copy"><strong>${escapeHtml(item.name)}</strong><span>${escapeHtml(item.detail)}</span></span>
  <span class="demo-size" data-demo-size>${demoSizeLabel(item.mb)}</span>
</label>`,
  )
  .join('\n');

const demoSecurityChecks = [
  { name: 'Microsoft Defender antivirus', detail: 'Antivirus is on and real-time protection is watching files (sample).', state: 'Good' },
  { name: 'Real-time protection', detail: 'Definition age: 2 days (sample).', state: 'Good' },
  { name: 'Windows Firewall', detail: 'Domain, private, and public profiles are all on (sample).', state: 'Good' },
  { name: 'Secure Boot', detail: 'Secure Boot is enabled on this sample device.', state: 'Good' },
  { name: 'User Account Control', detail: 'Administrator approval prompts are on (sample).', state: 'Good' },
  { name: 'BitLocker drive encryption', detail: 'The system drive is encrypted and protection is on (sample).', state: 'Good' },
  { name: 'Windows Update', detail: '1 quality update is pending (sample).', state: 'Check' },
];
const demoSecurityRows = demoSecurityChecks
  .map(
    (item) => `<div class="demo-row">
  <span class="demo-row-copy"><strong>${escapeHtml(item.name)}</strong><span>${escapeHtml(item.detail)}</span></span>
  <span class="demo-pill demo-pill--${item.state === 'Good' ? 'good' : 'check'}">${escapeHtml(item.state)}</span>
</div>`,
  )
  .join('\n');

const demoStartupApps = [
  { key: 'clouddrive', name: 'CloudDrive Sync', impact: 4.1, defaultOn: true },
  { key: 'gamelauncher', name: 'Game Launcher Helper', impact: 3.2, defaultOn: true },
  { key: 'rgbservice', name: 'RGB Lighting Service', impact: 2.4, defaultOn: true },
  { key: 'chattray', name: 'Chat App Tray', impact: 1.6, defaultOn: true },
  { key: 'vpnhelper', name: 'VPN Auto-Connect', impact: 2.2, defaultOn: false },
].map((item) => ({
  ...item,
  detail: `${item.impact >= 3 ? 'High' : item.impact >= 2 ? 'Medium' : 'Low'} startup impact · starts with Windows (sample entry)`,
}));
const demoStartupRows = demoStartupApps.map((item) => demoSwitchHtml('startup', item)).join('\n');

const demoNetworkTweaks = [
  { key: 'low-latency', name: 'Low-latency TCP tweak', detail: 'Adds TcpAckFrequency=1, TCPNoDelay=1, and TcpDelAckTicks=0 to the sample adapter. A restart or adapter reset may be needed.', defaultOn: false },
  { key: 'autotuning', name: 'Reset TCP autotuning to normal', detail: 'Sets Windows TCP receive-window autotuning back to normal for the sample PC.', defaultOn: false },
  { key: 'flush-dns', name: 'Flush DNS cache', detail: 'Clears the sample DNS resolver cache so names are looked up again.', defaultOn: false },
];
const demoNetworkRows = demoNetworkTweaks.map((item) => demoSwitchHtml('network', item)).join('\n');

const demoQuickTasks = [
  {
    label: 'DISM / RestoreHealth',
    desc: 'Repair the Windows component store',
    cmd: 'DISM /Online /Cleanup-Image /RestoreHealth',
    icon: 'wrench',
  },
  {
    label: 'sfc /scannow',
    desc: 'Verify and repair protected system files',
    cmd: 'sfc /scannow',
    icon: 'terminal',
  },
  {
    label: 'dxdiag',
    desc: 'Write a DirectX diagnostic report',
    cmd: 'dxdiag /t report.txt',
    icon: 'monitor',
  },
  {
    label: 'Memory Diagnostic',
    desc: 'Check RAM with Windows Memory Diagnostic',
    cmd: 'mdsched.exe',
    icon: 'cpu',
  },
];
const demoQuickRows = demoQuickTasks
  .map(
    (task) => `<button class="quick-task" type="button" data-demo-quick="${escapeHtml(task.cmd)}" data-demo-quick-label="${escapeHtml(task.label)}">
  <span class="quick-icon" aria-hidden="true">${icon(task.icon)}</span>
  <span class="quick-copy"><strong>${escapeHtml(task.label)}</strong><span>${escapeHtml(task.desc)}</span></span>
  <span class="mini-state">Not run</span>
</button>`,
  )
  .join('\n');

const demoProcessRows = [
  { name: 'ferrite.exe', pid: '10412', cpu: '0.8%', ram: '48 MB' },
  { name: 'explorer.exe', pid: '3108', cpu: '1.2%', ram: '112 MB' },
  { name: 'svchost.exe', pid: '2480', cpu: '0.1%', ram: '16 MB' },
  { name: 'chrome.exe', pid: '11904', cpu: '2.4%', ram: '684 MB' },
];
const demoProcessTableRows = demoProcessRows
  .map(
    (row) => `<tr>
  <td>${escapeHtml(row.name)}</td>
  <td>${escapeHtml(row.pid)}</td>
  <td>${escapeHtml(row.cpu)}</td>
  <td>${escapeHtml(row.ram)}</td>
  <td><span class="demo-pill demo-pill--neutral">Not checked</span></td>
</tr>`,
  )
  .join('\n');

const previewGroups = [
  {
    label: 'Home',
    items: [
      {
        key: 'overview',
        label: 'Overview',
        icon: 'home',
        title: 'System overview',
        subtitle: "Sample snapshot of Ferrite's home page. None of these numbers come from your PC.",
      },
    ],
  },
  {
    label: 'Diagnostics & Repair',
    items: [
      {
        key: 'diagnostics',
        label: 'Diagnostics',
        icon: 'wrench',
        title: 'Repair & diagnostics',
        subtitle: 'Run DISM, SFC, dxdiag, and Windows Memory Diagnostic and watch the output as it comes in.',
      },
      {
        key: 'bsod',
        label: 'BSOD analyzer',
        icon: 'alert',
        title: 'BSOD analyzer',
        subtitle: 'Look through Windows bug checks and crash dump files on this PC. Nothing gets uploaded.',
      },
      {
        key: 'restore',
        label: 'System Restore',
        icon: 'history',
        title: 'System Restore',
        subtitle: 'See your restore points, create one before a change, or go back to an earlier point.',
      },
      {
        key: 'eventlog',
        label: 'Event log',
        icon: 'list',
        title: 'Event log & reliability',
        subtitle: 'Read recent Windows errors and warnings in plain English. See what happened, what matters, and what to try.',
      },
      {
        key: 'hardware-checks',
        label: 'Hardware checks',
        icon: 'monitor',
        title: 'Hardware checks',
        subtitle: 'Read-only checks for Resizable BAR, RAM speed, monitor refresh rate, and anti-cheat readiness.',
      },
    ],
  },
  {
    label: 'Disk & Cleanup',
    items: [
      {
        key: 'cleaner',
        label: 'Cleaner',
        icon: 'sparkles',
        title: 'Cleanup',
        subtitle: 'Measure temp files and caches first. Then delete only what you picked.',
      },
      {
        key: 'disk',
        label: 'Disk tools',
        icon: 'hard-drive',
        title: 'Disk tools',
        subtitle: 'Check drive health, temperature, and S.M.A.R.T. or NVMe data on this PC. Nothing gets uploaded.',
      },
      {
        key: 'files',
        label: 'Files',
        icon: 'folder',
        title: 'Files, caches & privacy',
        subtitle: 'Map folder sizes on a drive, find duplicates, clear app caches, and clean browser and app data.',
      },
      {
        key: 'uninstaller',
        label: 'Uninstaller',
        icon: 'package',
        title: 'Installed applications',
        subtitle: 'Look through installed apps and start their official uninstallers.',
      },
    ],
  },
  {
    label: 'Security & Monitoring',
    items: [
      {
        key: 'security',
        label: 'Security',
        icon: 'shield',
        title: 'Security checks',
        subtitle: 'Check selected Windows security settings and manage one user-selected Game Folder Defender exclusion.',
      },
      {
        key: 'processes',
        label: 'Processes',
        icon: 'activity',
        title: 'Processes & VirusTotal',
        subtitle: 'See what is running and check executable hashes with VirusTotal when you ask.',
      },
    ],
  },
  {
    label: 'Performance & Network',
    items: [
      {
        key: 'startup',
        label: 'Startup',
        icon: 'power',
        title: 'Startup apps',
        subtitle: 'See what starts with Windows and switch entries on or off without deleting anything.',
      },
      {
        key: 'ram',
        label: 'RAM booster',
        icon: 'cpu',
        title: 'RAM booster',
        subtitle: 'Trim cached RAM when you click, or let the booster do it when free memory runs low.',
      },
      {
        key: 'network',
        label: 'Network',
        icon: 'globe',
        title: 'Network optimizer',
        subtitle: 'Check adapters, run a speed test, and change TCP settings.',
      },
      {
        key: 'tweaks',
        label: 'Tweaks & tuning',
        icon: 'settings',
        title: 'Tweaks & tuning',
        subtitle: 'Apply safe, reversible Windows tweaks. Ferrite backs up the original state first and logs every change.',
      },
      {
        key: 'updates',
        label: 'Updates',
        icon: 'download',
        title: 'Updates',
        subtitle: 'Update apps with winget and check GPU driver age from official vendor pages.',
      },
    ],
  },
];

const previewTabItems = previewGroups.flatMap((group) => group.items);

const demoInfoPanels = {
  diagnostics: {
    cardTitle: 'Repair commands',
    note: 'Sample commands only. Nothing runs in this browser preview. In the real app, DISM and SFC need Administrator rights.',
    rows: [
      { title: 'DISM /Online /Cleanup-Image /RestoreHealth', detail: 'Repairs the Windows component store and streams output live.', tag: 'Needs admin', tone: 'neutral' },
      { title: 'sfc /scannow', detail: 'Checks protected system files and repairs what it can.', tag: 'Needs admin', tone: 'neutral' },
      { title: 'dxdiag /t report.txt', detail: 'Writes a DirectX diagnostic report to the reports folder.', tag: 'No admin', tone: 'good' },
      { title: 'mdsched.exe', detail: 'Windows Memory Diagnostic. Windows restarts to run it.', tag: 'Restart', tone: 'check' },
    ],
  },
  bsod: {
    cardTitle: 'Recent crash records',
    note: 'Ferrite reads local bug check records and dump headers. It uploads nothing and downloads no symbols.',
    rows: [
      { title: 'Bug check 0x0000007E (sample)', detail: 'SYSTEM_THREAD_EXCEPTION_NOT_HANDLED · sample crash record', tag: 'Sample', tone: 'neutral' },
      { title: 'Minidump 121026-12345-01.dmp (sample)', detail: 'Local dump listing with header timestamp', tag: 'Local only', tone: 'good' },
    ],
  },
  restore: {
    cardTitle: 'Sample restore points',
    note: 'Creating or restoring a point needs Administrator rights and a confirmation. A restore restarts your PC and can remove apps and drivers added later.',
    rows: [
      { title: 'Before graphics driver update (sample)', detail: 'Sample point #84 · System image', tag: 'Sample', tone: 'neutral' },
      { title: 'Before monthly updates (sample)', detail: 'Sample point #83 · Critical update', tag: 'Sample', tone: 'neutral' },
    ],
  },
  eventlog: {
    cardTitle: 'Sample event explanations',
    note: 'Ferrite reads the System and Application logs, then explains common events in plain English. It never clears or uploads logs.',
    rows: [
      { title: 'WHEA-Logger · Event 17', detail: 'A corrected hardware error was recorded. Worth checking if it repeats.', tag: 'Worth checking', tone: 'cyan' },
      { title: 'Windows Update Client · Event 20', detail: 'Windows Update installed an update successfully. Usually harmless.', tag: 'Usually harmless', tone: 'neutral' },
      { title: 'DCOM · Event 10029', detail: 'A per-user server was denied locally. Routine on many PCs.', tag: 'Usually harmless', tone: 'neutral' },
    ],
  },
  disk: {
    cardTitle: 'Sample drive health',
    note: 'Ferrite reads health, temperature, S.M.A.R.T. or NVMe data through Windows. Defragment and Trim ask first and use defrag.exe.',
    rows: [
      { title: 'Sample NVMe SSD · 1 TB', detail: 'Good · 32 °C · NVMe health log read from Windows', tag: 'Good', tone: 'good' },
      { title: 'Sample SATA HDD · 4 TB', detail: 'Caution · Reallocated sector count reported by the drive', tag: 'Caution', tone: 'check' },
    ],
  },
  files: {
    cardTitle: 'Ways to clear space',
    note: 'Scans only read metadata. File deletion is permanent, skips locked files and links, and never leaves the scanned locations. Folder deletion is off during whole-drive scans.',
    rows: [
      { title: 'Folder map', detail: 'Pick a whole drive, then select Scan locations. NTFS whole drives use the Master File Table when elevated. Every map block gets a thin box, split folders get a frame and a name header when there is room, drive labels show Windows volume names, click a folder block to zoom in, and only a deleted file\'s small block turns red.', tag: 'Read-only scan', tone: 'good' },
      { title: 'Duplicate files', detail: 'Uses the same whole-drive dropdown. Compares by size, then SHA-256. Delete asks first.', tag: 'Confirm first', tone: 'neutral' },
      { title: 'App caches & privacy cleaner', detail: 'Clears cache contents, browser data, and app leftovers from fixed paths.', tag: 'Confirm first', tone: 'neutral' },
    ],
  },
  uninstaller: {
    cardTitle: 'Sample installed apps',
    note: 'Ferrite lists apps from the Windows registry and starts the app’s own uninstaller after confirmation. It never deletes app files itself.',
    rows: [
      { title: 'Sample App A · 2.4.1', detail: 'Sample Publisher · installed 2026-01-15 · 64-bit view', tag: 'Sample', tone: 'neutral' },
      { title: 'Sample App B · 1.0.0', detail: 'Sample Publisher · installed 2025-11-02 · 32-bit view', tag: 'Sample', tone: 'neutral' },
    ],
  },
  ram: {
    cardTitle: 'Sample memory snapshot',
    note: 'Clear cached RAM trims working sets for processes Ferrite can open. It never closes apps. Booster settings stay on your PC.',
    rows: [
      { title: 'Physical memory · 42% in use (sample)', detail: '13.4 GB of 32 GB in use · 18.6 GB available', tag: 'Sample', tone: 'neutral' },
      { title: 'Background booster off (sample)', detail: 'Optional: trim cached working sets while Ferrite is open when free memory drops.', tag: 'Off', tone: 'neutral' },
    ],
  },
  'hardware-checks': {
    cardTitle: 'Sample hardware checks',
    note: 'The real page only reads hardware and firmware status. It never changes BIOS, firmware, or Windows settings.',
    rows: [
      { title: 'Resizable BAR (sample)', detail: 'Large Memory Range found on the primary discrete GPU', tag: 'Optimal', tone: 'good' },
      { title: 'RAM speed (sample)', detail: 'Configured clock below rated speed · check XMP or EXPO in BIOS', tag: 'Action Recommended', tone: 'check' },
      { title: 'Security and anti-cheat (sample)', detail: 'Secure Boot, TPM 2.0, and Memory Integrity status with a neutral trade-off note', tag: 'Read-only', tone: 'cyan' },
    ],
  },
  tweaks: {
    cardTitle: 'Sample reversible tweaks',
    note: 'The real page saves a timestamped backup before a confirmed change. Revert restores the saved state and every action is logged.',
    rows: [
      { title: 'Game Mode and Game Bar capture (sample)', detail: 'Gaming tab · reads current Windows state · backs up before changing', tag: 'Reversible', tone: 'good' },
      { title: 'Classic context menu and power plans (sample)', detail: 'Enthusiast tab · prompts to restart Explorer · powercfg switcher', tag: 'Needs admin for some', tone: 'neutral' },
      { title: 'Create restore point (sample)', detail: 'Checkpoint-Computer with description Ferrite Pre-Tweak', tag: 'Confirm first', tone: 'check' },
    ],
  },
  updates: {
    cardTitle: 'Sample update checks',
    note: 'The real page loads winget upgrades in the background, reruns them when you refresh or confirm an update, and opens official vendor pages in your browser. It does not download drivers.',
    rows: [
      { title: 'Sample App · 1.4.0 to 1.5.0', detail: 'winget upgrade streams live output and reports non-zero exits', tag: 'Sample', tone: 'neutral' },
      { title: 'Sample GPU driver · 2025-01-15 (sample)', detail: 'Older than 90 days · official NVIDIA, AMD, or Intel page', tag: 'Check official source', tone: 'check' },
    ],
  },
  processes: {
    cardTitle: 'What the real page shows',
    note: 'Ending or restarting a process asks for confirmation. Protected processes and hidden paths stay marked Unavailable.',
    rows: [
      { title: 'Apps and tree views', detail: 'CPU, memory, disk and network use, plus executable path and local SHA-256 hash.', tag: 'In the app', tone: 'cyan' },
      { title: 'VirusTotal check', detail: 'Sends only the SHA-256 hash, with your key from Windows Credential Manager.', tag: 'On request', tone: 'neutral' },
    ],
  },
};

function previewInfoPanelHtml(item) {
  const info = demoInfoPanels[item.key];
  if (!info) return '';
  const rows = info.rows
    .map(
      (row) => `<div class="demo-row">
  <span class="demo-row-copy"><strong>${escapeHtml(row.title)}</strong><span>${escapeHtml(row.detail)}</span></span>
  <span class="demo-pill demo-pill--${row.tone || 'neutral'}">${escapeHtml(row.tag)}</span>
</div>`,
    )
    .join('\n');
  return `<div class="preview-panel" role="tabpanel" id="preview-panel-${item.key}" aria-labelledby="preview-tab-${item.key}" data-demo-panel="${item.key}" hidden>
  <div class="dash-card">
    <div class="card-head"><h4>${escapeHtml(info.cardTitle)}</h4><span class="sample-tag">Sample data</span></div>
    <div class="demo-list">${rows}</div>
    <p class="sample-note">${icon('info')}<span>${escapeHtml(info.note)}</span></p>
  </div>
</div>`;
}

const previewTabButtons = previewGroups
  .map(
    (group) => `<div class="preview-group" role="presentation">
  <div class="preview-group-label" aria-hidden="true">${escapeHtml(group.label)}</div>
  ${group.items
    .map(
      (item) => `<button class="preview-tab${item.key === 'overview' ? ' is-active' : ''}" type="button" role="tab" id="preview-tab-${item.key}" aria-selected="${item.key === 'overview' ? 'true' : 'false'}" aria-controls="preview-panel-${item.key}" tabindex="${item.key === 'overview' ? '0' : '-1'}" data-demo-tab="${item.key}" data-demo-title="${escapeHtml(item.title)}" data-demo-subtitle="${escapeHtml(item.subtitle)}">${icon(item.icon)}<span>${escapeHtml(item.label)}</span></button>`,
    )
    .join('\n  ')}
</div>`,
  )
  .join('\n');

const overviewPanelHtml = `<div class="preview-panel is-active" role="tabpanel" id="preview-panel-overview" aria-labelledby="preview-tab-overview" data-demo-panel="overview">
  <div class="kpi-grid">
    <div class="kpi-card kpi-health">
      <div class="gauge-wrap">
        <svg class="gauge-svg" viewBox="0 0 64 64" aria-hidden="true">
          <circle cx="32" cy="32" r="26" fill="none" stroke="var(--surface-3)" stroke-width="6" />
          <circle cx="32" cy="32" r="26" fill="none" stroke="url(#gaugeGrad)" stroke-width="6" stroke-linecap="round" stroke-dasharray="163.36" stroke-dashoffset="6.5" transform="rotate(-90 32 32)" />
          <defs><linearGradient id="gaugeGrad" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#e86c3a" /><stop offset="100%" stop-color="#3bb2b8" /></linearGradient></defs>
        </svg>
        <span class="gauge-value">96%</span>
      </div>
      <div>
        <div class="kpi-label">System health</div>
        <div class="kpi-state">Healthy (sample)</div>
        <div class="kpi-foot">No scan ran in this preview</div>
      </div>
    </div>
    <div class="kpi-card">
      <div class="kpi-top">
        <div><div class="kpi-label">CPU usage</div><div class="kpi-value">14% <span>4.1 GHz</span></div></div>
        <span class="mini-tag">Sample</span>
      </div>
      <svg class="sparkline" viewBox="0 0 120 30" preserveAspectRatio="none" aria-hidden="true">
        <path d="M0 24 L15 22 L30 25 L45 18 L60 20 L75 12 L90 19 L105 16 L120 14 L120 30 L0 30 Z" fill="var(--cyan)" fill-opacity="0.12" />
        <path d="M0 24 L15 22 L30 25 L45 18 L60 20 L75 12 L90 19 L105 16 L120 14" fill="none" stroke="var(--cyan)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
      <div class="kpi-foot">42 °C · 24 threads (sample)</div>
    </div>
    <div class="kpi-card">
      <div class="kpi-top">
        <div><div class="kpi-label">Memory (RAM)</div><div class="kpi-value">42% <span>13.4 / 32 GB</span></div></div>
        <span class="mini-tag">Sample</span>
      </div>
      <div class="progress-track" aria-hidden="true"><span class="progress-fill progress-fill--warm" style="width:42%"></span></div>
      <div class="kpi-foot">DDR5 · 5200 MT/s (sample)</div>
    </div>
    <div class="kpi-card">
      <div class="kpi-top">
        <div><div class="kpi-label">System storage</div><div class="kpi-value">76% <span>Free</span></div></div>
        <span class="mini-tag">Sample</span>
      </div>
      <div class="progress-track" aria-hidden="true"><span class="progress-fill progress-fill--cyan" style="width:24%"></span></div>
      <div class="kpi-foot">1.2 TB / 2.0 TB · no errors (sample)</div>
    </div>
  </div>

  <div class="dash-grid">
    <div class="dash-card">
      <div class="card-head"><h4>${icon('wrench')} Quick maintenance &amp; repairs</h4><span class="sample-tag">Preview only</span></div>
      <div class="quick-grid">${demoQuickRows}</div>
      <p class="sample-status" role="status" aria-live="polite" data-demo-quick-status>Preview only. Pick a task to see the local command Ferrite would run. Nothing runs here.</p>
    </div>
    <div class="dash-card">
      <div class="card-head"><h4>${icon('sparkles')} Disk clutter &amp; junk</h4><span class="sample-tag">Sample</span></div>
      <p class="clutter-copy"><strong data-demo-sample-freed>3.41 GB</strong> freed total <span>·</span> <em data-demo-sample-recoverable>2.1 GB</em> recoverable (sample)</p>
      <div class="clutter-bar" aria-hidden="true"><span class="seg-rust" style="width:55%"></span><span class="seg-amber" style="width:28%"></span><span class="seg-cyan" style="width:17%"></span></div>
      <div class="clutter-legend"><span>Temp 1.2G</span><span>Shader 0.6G</span><span>Logs 0.3G</span></div>
      <button class="btn-preview-clean" type="button" data-demo-clean-temp>Clean sample files</button>
      <p class="sample-status" role="status" aria-live="polite" data-demo-clean-temp-status>Sample numbers only. Nothing on your PC changes.</p>
    </div>
  </div>

  <div class="dash-card">
    <div class="card-head"><h4>${icon('shield')} Sample security &amp; process monitor</h4><span class="sample-tag">Sample rows · not checked</span></div>
    <div class="table-scroll">
      <table class="sample-table">
        <thead><tr><th>Process</th><th>PID</th><th>CPU</th><th>RAM</th><th>VirusTotal status</th></tr></thead>
        <tbody>${demoProcessTableRows}</tbody>
      </table>
    </div>
    <p class="sample-note">${icon('info')}<span>Sample rows only. In the real app, VirusTotal checks send only a SHA-256 hash with your own API key, and only when you ask.</span></p>
  </div>
</div>`;

const cleanerPanelHtml = `<div class="preview-panel" role="tabpanel" id="preview-panel-cleaner" aria-labelledby="preview-tab-cleaner" data-demo-panel="cleaner" hidden>
  <div class="dash-card">
    <div class="card-head"><h4>${icon('sparkles')} Cleaner categories</h4><span class="sample-tag">Sample data</span></div>
    <div class="demo-toolbar">
      <div class="demo-stats">
        <div class="demo-stat"><span>Selected now</span><strong data-demo-clean-total>${demoSizeLabel(demoCleanDefaultTotal)}</strong></div>
        <div class="demo-stat"><span>Freed in this demo</span><strong data-demo-freed>0 MB</strong></div>
      </div>
      <button class="demo-btn" type="button" data-demo-select-all>Clear selection</button>
    </div>
    <div class="demo-list">${demoCleanRows}</div>
    <div class="demo-actions">
      <button class="demo-btn demo-btn--primary" type="button" data-demo-clean-scan>Scan preview</button>
      <button class="demo-btn" type="button" data-demo-clean-run disabled>Clean preview</button>
      <span class="demo-hint">Scan runs first so you can check the size, the same as the real Cleaner.</span>
    </div>
    <p class="demo-status" role="status" aria-live="polite" data-demo-clean-status>Nothing scanned yet in this preview.</p>
  </div>
</div>`;

const securityPanelHtml = `<div class="preview-panel" role="tabpanel" id="preview-panel-security" aria-labelledby="preview-tab-security" data-demo-panel="security" hidden>
  <div class="dash-card">
    <div class="card-head"><h4>${icon('shield')} Security checks</h4><span class="sample-tag">Sample data</span></div>
    <div class="demo-actions">
      <button class="demo-btn demo-btn--primary" type="button" data-demo-security-run>Run check preview</button>
      <span class="demo-hint" data-demo-security-time>Not checked yet in this preview.</span>
    </div>
    <div class="demo-list">${demoSecurityRows}</div>
    <p class="demo-status" role="status" aria-live="polite" data-demo-security-status>The real Security page only reads settings, except for a Defender quick scan or user-selected folder exclusion you confirm first.</p>
  </div>
</div>`;

const startupPanelHtml = `<div class="preview-panel" role="tabpanel" id="preview-panel-startup" aria-labelledby="preview-tab-startup" data-demo-panel="startup" hidden>
  <div class="dash-card">
    <div class="card-head"><h4>${icon('power')} Startup apps</h4><span class="sample-tag">Sample entries</span></div>
    <div class="demo-list">${demoStartupRows}</div>
    <p class="demo-status" role="status" aria-live="polite" data-demo-startup-summary>Estimated startup time: 16.0s (sample).</p>
  </div>
</div>`;

const networkPanelHtml = `<div class="preview-panel" role="tabpanel" id="preview-panel-network" aria-labelledby="preview-tab-network" data-demo-panel="network" hidden>
  <div class="dash-card">
    <div class="card-head"><h4>${icon('globe')} Network optimizer</h4><span class="sample-tag">Sample data</span></div>
    <div class="demo-device">
      <div class="demo-device-head"><span class="demo-device-icon" aria-hidden="true">${icon('globe')}</span><div><strong>Ethernet</strong><span>1 Gbps link · 192.0.2.24 (sample address)</span></div></div>
      <dl class="demo-specs">
        <div><dt>DNS resolver</dt><dd>From your router (sample)</dd></div>
        <div><dt>TCP auto-tuning</dt><dd>Normal</dd></div>
      </dl>
    </div>
    <div class="demo-list">${demoNetworkRows}</div>
    <p class="demo-status" role="status" aria-live="polite" data-demo-network-summary>0 network actions on in this sample plan.</p>
    <p class="sample-note">${icon('info')}<span>The real Network page can apply TCP settings, flush DNS, reset Winsock after confirmation, and run Speedtest.net tests. This preview only updates the sample switches.</span></p>
  </div>
</div>`;

const infoPanelsHtml = previewTabItems
  .filter((item) => demoInfoPanels[item.key])
  .map(previewInfoPanelHtml)
  .join('\n');

const previewHtml = `<div class="preview-wrap" id="preview" aria-labelledby="preview-title">
  <h2 id="preview-title" class="preview-title">Try Ferrite in your browser</h2>
  <p class="preview-lead">Sample data only. Click the sidebar and controls to see how the app feels. Nothing here reads or changes your PC.</p>
  <div class="app-demo" data-demo>
    <div class="preview-shell">
      <div class="preview-titlebar">
        <div class="preview-title-left">
          ${markLargePng ? '<img src="assets/mark-128.png" alt="" width="22" height="22">' : ''}
          <span class="preview-titlebar-text">Ferrite <span class="preview-titlebar-extra">· The Swiss Army knife for Windows 11</span></span>
        </div>
        <div class="preview-title-right">
          <span class="window-dots" aria-hidden="true"><i></i><i></i><i></i></span>
          <span class="preview-pill">Browser preview</span>
        </div>
      </div>
      <div class="preview-body">
        <aside class="preview-sidebar" aria-label="Preview navigation">
          <div class="preview-brand">
            ${markLargePng ? '<img src="assets/mark-128.png" alt="" width="30" height="30">' : ''}
            <div><strong>Ferrite</strong><span>Swiss Army knife for Win11</span></div>
          </div>
          <div class="preview-nav" id="preview-nav" role="tablist" aria-label="Ferrite sections" aria-orientation="vertical">
            ${previewTabButtons}
          </div>
          <div class="preview-sidebar-footer">
            <div class="preview-settings-row" role="note" title="Theme, startup, and GitHub support settings are in the app.">
              ${icon('settings')}
              <span>Settings</span>
              <span class="preview-settings-note">In the app</span>
            </div>
            <div class="elevation-card">
            <div class="elevation-head">
              <span class="elevation-icon" aria-hidden="true">${icon('lock')}</span>
              <div><strong>Standard user</strong><span>Limited access</span></div>
            </div>
            <button class="elevation-btn" type="button" data-demo-elevate>${icon('shield')}<span>Run as administrator</span></button>
          </div>
          </div>
        </aside>
        <div class="preview-main">
          <div class="preview-head">
            <div>
              <h3 data-demo-title>System overview</h3>
              <p data-demo-subtitle>Sample snapshot of Ferrite&rsquo;s home page. None of these numbers come from your PC.</p>
            </div>
            <div class="preview-head-tags">
              <span class="preview-tag preview-tag--rust">Sample data</span>
              <span class="preview-tag">Nothing touches your PC</span>
            </div>
          </div>
          ${overviewPanelHtml}
          ${cleanerPanelHtml}
          ${securityPanelHtml}
          ${startupPanelHtml}
          ${networkPanelHtml}
          ${infoPanelsHtml}
        </div>
      </div>
      <div class="preview-statusbar">
        <p>${icon('info')}<span><strong>Preview only.</strong> Sample data on this page. The real Ferrite app asks before it changes anything.</span></p>
        <button class="preview-reset" type="button" data-demo-reset>Reset preview</button>
      </div>
    </div>
  </div>
  <p class="preview-footnote">${icon('info')}<span>This preview is HTML and JavaScript on this page. The real Ferrite app is a Windows program that asks before it changes anything. <a href="#download">Download it</a> when you want the real tools.</span></p>
  <noscript><p class="preview-noscript">${icon('info')}<span>JavaScript is off, so this static sample shows only the Overview. The sidebar tabs, switches, and preview buttons need JavaScript.</span></p></noscript>
</div>`;

const heroSizeMeta = assetSize ? `${formatBytes(assetSize)} · ` : '';
const heroReleaseLink = apiLatest
  ? `<a href="${escapeHtml(apiLatest.url)}" target="_blank" rel="noopener noreferrer">Release notes ${icon('external')}</a>`
  : `<a href="${escapeHtml(links.releases)}" target="_blank" rel="noopener noreferrer">All releases ${icon('external')}</a>`;

const galleryMedia = mediaItems.filter((item) => !item.isVideo);
const videoMedia = mediaItems.filter((item) => item.isVideo);
const hasMedia = mediaItems.length > 0;
const hasScreenshotsSection = screenshots.length > 0 || hasMedia;

function storyCardHtml(title, markdown, iconName) {
  return `<article class="story-card glass-card reveal">
  <div class="feature-top">
    <span class="feature-icon" aria-hidden="true">${icon(iconName)}</span>
    <h3>${escapeHtml(title)}</h3>
  </div>
  <div class="md">${renderBlocks(markdown, renderContext)}</div>
</article>`;
}

const storySection = hasStory
  ? `<section class="section" id="why-ferrite" aria-labelledby="why-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Why Ferrite</p>
      <h2 id="why-title">Why <span class="accent-text">Ferrite</span>?</h2>
      <p class="section-lead">Named for strength, clarity, and cutting out noise.</p>
    </div>
    <div class="story-grid">
      ${nameStory ? storyCardHtml('Why the Name Ferrite?', nameStory, 'zap') : ''}
      ${swissStory ? storyCardHtml('The Swiss Army Knife for Windows 11', swissStory, 'wrench') : ''}
    </div>
  </div>
</section>`
  : '';

const featuresSection = featureCards.length
  ? `<section class="section section-alt" id="features" aria-labelledby="features-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Features</p>
      <h2 id="features-title">Every tool in one window</h2>
      <p class="section-lead">Repairs, cleanup, security checks, disk tools, and app management in one small app. This list comes from the README every time the site rebuilds.</p>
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
  ? `<section class="section" id="screenshots" aria-labelledby="screenshots-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">${screenshots.length ? 'Screenshots' : 'Media'}</p>
      <h2 id="screenshots-title">${screenshots.length ? 'See Ferrite on Windows 11' : 'See Ferrite in action'}</h2>
      <p class="section-lead">Real screenshots and short clips from the app. New images added to the repo show up here on the next update.</p>
    </div>
    ${mediaBlock}
    ${screenshots.length ? `<div class="shot-grid">${screenshots.map((shot) => galleryButton(shot, 'screenshots')).join('\n')}</div>` : ''}
    ${screenshots.length ? `<p class="section-note">${icon('info')}<span>Screenshots are sanitized captures from a real Windows 11 PC. The user folder path on the Cleaner page is blurred, and no personal details are shown.</span></p>` : ''}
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

const downloadSection = `<section class="section section-alt" id="download" aria-labelledby="download-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Download</p>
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
            <span class="download-meta">${heroSizeMeta}Windows 11 x64 · portable .exe</span>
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

const installSection = `<section class="section" id="install" aria-labelledby="install-title">
  <div class="container">
    <div class="section-head reveal">
      <p class="eyebrow">Quick start</p>
      <h2 id="install-title">Quick start &amp; build from source</h2>
      <p class="section-lead">Free and open source under GPL-3.0. Build the native Windows 11 app with Cargo, or download the latest portable release above.</p>
    </div>
    <div class="install-grid">
      <div class="code-window reveal">
        <div class="code-head">
          <span class="code-title"><i class="code-dot code-dot--red"></i><i class="code-dot code-dot--amber"></i><i class="code-dot code-dot--green"></i><span>PowerShell</span></span>
          <button class="copy-btn" type="button" data-copy="#build-command">${icon('copy')}<span class="copy-label">Copy</span></button>
        </div>
        <pre><code id="build-command">git clone ${escapeHtml(repoUrl)}.git
cd ${escapeHtml(repoName)}
cargo build --release
.\\target\\release\\ferrite.exe</code></pre>
      </div>
      <div class="install-aside reveal">
        <div class="prereq-grid">
          <div class="prereq-card"><span class="prereq-label">OS</span><strong>Windows 11 (x64)</strong><span>Windows 10 22H2 should also work.</span></div>
          <div class="prereq-card"><span class="prereq-label">Build tools</span><strong>Rust stable 1.80+</strong><span>MSVC toolchain, Visual Studio 2022 C++ build tools, and a Windows 10/11 SDK.</span></div>
          <div class="prereq-card"><span class="prereq-label">Optional</span><strong>VirusTotal API key</strong><span>Stored only in Windows Credential Manager when you save it in the app.</span></div>
        </div>
        <p class="install-note">${icon('book')}<span>Read the <a href="${escapeHtml(links.contributing)}" target="_blank" rel="noopener noreferrer">contributing guide</a> before you send a change. For development, run <code>cargo run --release</code>.</span></p>
      </div>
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

const brandMarkup = `${markLargePng ? '<img src="assets/mark-128.png" alt="" width="36" height="36">' : ''}<span class="brand-copy"><span class="brand-name">Ferrite</span><span class="brand-sub">Rust • Win11</span></span>`;

const html = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(title)} — ${escapeHtml(tagline)}</title>
  <meta name="description" content="${escapeHtml(description)}">
  <meta name="color-scheme" content="dark light">
  <meta name="theme-color" content="#0f1115" media="(prefers-color-scheme: dark)">
  <meta name="theme-color" content="#f5f6f8" media="(prefers-color-scheme: light)">
  <link rel="canonical" href="${escapeHtml(siteUrl)}">
  <meta property="og:type" content="website">
  <meta property="og:site_name" content="Ferrite">
  <meta property="og:title" content="${escapeHtml(`${title} — ${tagline}`)}">
  <meta property="og:description" content="${escapeHtml(description)}">
  <meta property="og:url" content="${escapeHtml(siteUrl)}">
  <meta property="og:image" content="${escapeHtml(ogImageUrl)}">
  <meta property="og:image:width" content="1120">
  <meta property="og:image:height" content="630">
  <meta property="og:image:alt" content="Ferrite logo">
  <meta name="twitter:card" content="summary_large_image">
  <meta name="twitter:title" content="${escapeHtml(`${title} — ${tagline}`)}">
  <meta name="twitter:description" content="${escapeHtml(description)}">
  <meta name="twitter:image" content="${escapeHtml(ogImageUrl)}">
  ${faviconPng ? '<link rel="icon" type="image/png" href="favicon.png">' : ''}
  ${markLargePng ? '<link rel="apple-touch-icon" href="assets/mark-128.png">' : ''}
  <link rel="stylesheet" href="styles.css">
  <script>/* Theme preference before first paint; falls back to the system theme. */(function(){try{var t=localStorage.getItem('ferrite-theme');if(t==='light'||t==='dark')document.documentElement.dataset.theme=t;}catch(e){}})();</script>
  <script type="application/ld+json">${jsonLd}</script>
  <script src="app.js" defer></script>
  <script src="demo.js" defer></script>
</head>
<body id="top">
  <a class="skip-link" href="#main">Skip to content</a>
  <div id="toast-container" class="toast-container" aria-live="polite" aria-atomic="false"></div>

  <header class="site-header">
    <div class="container header-inner">
      <a class="brand" href="#top" aria-label="Ferrite home">
        ${brandMarkup}
      </a>
      <nav class="site-nav" id="site-nav" aria-label="Primary">
        <a href="#preview">Preview</a>
        ${hasStory ? '<a href="#why-ferrite">Why Ferrite</a>' : ''}
        ${featureCards.length ? '<a href="#features">Features</a>' : ''}
        ${screenshots.length ? '<a href="#screenshots">Screenshots</a>' : ''}
        <a href="#install">Install</a>
      </nav>
      <div class="header-actions">
        <button class="icon-btn theme-toggle" type="button" aria-label="Switch color theme" title="Switch color theme">
          <span class="theme-icon theme-icon--sun">${icon('sun')}</span>
          <span class="theme-icon theme-icon--moon">${icon('moon')}</span>
        </button>
        <a class="btn btn-secondary btn-sm header-github" href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer" aria-label="View Ferrite on GitHub">${icon('github')}<span>View on GitHub</span></a>
        <button class="icon-btn nav-toggle" type="button" aria-label="Open menu" aria-controls="site-nav" aria-expanded="false">
          <span class="nav-open">${icon('menu')}</span>
          <span class="nav-close">${icon('close')}</span>
        </button>
      </div>
    </div>
  </header>

  <main id="main">
    <section class="hero" aria-labelledby="hero-title">
      <div class="hero-bg" aria-hidden="true"></div>
      <div class="container hero-inner">
        <div class="version-badge">
          <span class="pulse" aria-hidden="true"></span>
          <span>${escapeHtml(releaseTag)}</span>
          <span class="dot">•</span>
          <span>GPL-3.0</span>
          <span class="dot">•</span>
          <span class="cyan-text">Built in Rust</span>
        </div>
        <h1 id="hero-title">The Swiss Army knife for <span class="grad">Windows 11.</span></h1>
        <p class="hero-lead">Repair Windows, clear junk, check running apps, and watch your drives without bouncing between a dozen tools.</p>
        <div class="hero-cta">
          <a class="btn btn-primary btn-lg" href="#download">${icon('download')}<span>Download for Windows 11</span></a>
          <a class="btn btn-secondary btn-lg" href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer">${icon('github')}<span>View source on GitHub</span></a>
        </div>
        <p class="hero-meta">One portable .exe<span class="dot">·</span>Windows 11 x64<span class="dot">·</span>No installer or telemetry<span class="dot">·</span>${heroReleaseLink}</p>
        ${previewHtml}
      </div>
    </section>

    ${storySection}

    ${featuresSection}

    ${screenshotsSection}

    ${downloadSection}

    ${installSection}

    ${contributeSection}
  </main>

  <footer class="site-footer">
    <div class="container footer-grid">
      <div class="footer-brand">
        <a class="brand" href="#top" aria-label="Back to top">
          ${brandMarkup}
        </a>
        <p>${escapeHtml(tagline)} Written in Rust, shipped as one .exe, with no telemetry.</p>
      </div>
      <nav class="footer-col" aria-label="Product">
        <h3>Product</h3>
        <a href="#preview">Try the preview</a>
        ${hasStory ? '<a href="#why-ferrite">Why Ferrite</a>' : ''}
        ${featureCards.length ? '<a href="#features">Features</a>' : ''}
        ${screenshots.length ? '<a href="#screenshots">Screenshots</a>' : ''}
        <a href="#download">Download</a>
        <a href="${escapeHtml(links.releases)}" target="_blank" rel="noopener noreferrer">Releases</a>
      </nav>
      <nav class="footer-col" aria-label="Project">
        <h3>Project</h3>
        <a href="${escapeHtml(links.github)}" target="_blank" rel="noopener noreferrer">GitHub</a>
        <a href="${escapeHtml(links.issues)}" target="_blank" rel="noopener noreferrer">Issues</a>
        <a href="${escapeHtml(links.contributing)}" target="_blank" rel="noopener noreferrer">Contributing</a>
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
