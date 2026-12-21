# Website media

This folder holds optional demo GIFs and short videos for the project website. The site builder scans it on every update, so a new file appears in the "In action" section without editing any HTML.

## Add a GIF or video

1. Capture the clip, then remove or blur every personal detail: user and computer names, account names, email addresses, profile paths, host names, IP or MAC addresses, adapter GUIDs, serial numbers, firmware versions, hardware models, installed app lists, process paths, and API keys.
2. Save the sanitized file in this folder. Supported formats: `.gif`, `.webm`, `.mp4`, `.png`, `.jpg`, `.jpeg`, `.webp`. Keep files small so the page stays fast.
3. Optional: add a title and caption in `site/content.json` under `"media"`, keyed by the file name (for example `"cleaner-demo.gif"`). Without an entry, the site uses a title made from the file name.
4. Commit and push to `main`. The website workflow rebuilds and deploys the page.

Never commit raw captures. Keep them in your system temp folder and delete them after use. The site shows the people and PC details you leave in an image, so inspect the final file before you push it.

Screenshots for the README gallery live in `docs/screenshots/` and are picked up from there.
