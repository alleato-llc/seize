# CLAUDE.md

`web/` is seize's landing page: Astro 5, a Preact theme toggle, TypeScript,
the same stack and stylesheet structure as the sibling `dorado`, `foxtrot`
and `katydid` sites.

- `src/pages/index.astro` is the page; its lists are data at the top, and
  `REPO` there is the one place for the repository URL.
- `src/styles/global.css`: the palette is dorado's, value for value. Change
  it there and here together.
- The icon is `../assets/icon.svg`, imported, never copied.
- Generated, never edited by hand: `public/screenshots/`,
  `public/apple-touch-icon.png` and `src/generated/tui.html`, by
  `../scripts/site-shots.sh` (it runs `tests/site.rs` of seize-gui and
  seize-tui). Run it when either frontend changes how it looks.

## Conventions

- No em dashes in the copy.
- Everything said is true of the code and in step with `../README.md` (the
  formats, the 307 of 320 Kaitai tests, the keys). Quoted command output is
  from real runs on `public/apple-touch-icon.png`, there called `seize.png`;
  run them again if the icon or the output changes.
- No new dependencies without asking.

## Deploy

A push to `main` that touches `web/` (or `assets/icon.svg`, `salpa.yaml` or
the workflow) deploys the page to `seize.alleato.dev`:
`.github/workflows/deploy-site.yml` runs `salpa deploy`, as `../salpa.yaml`
says. The bucket, the CDN and the deploy role belong to the infrastructure
repo (`nycjv321-infrastructure`, `projects/seize`).

## Verify

Check with `npm run build`, then look at it in both themes and at a phone's
width.
