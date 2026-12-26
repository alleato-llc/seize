// @ts-check
import { defineConfig } from "astro/config";
import preact from "@astrojs/preact";

// A static site: one page and a Preact island for the theme toggle.
export default defineConfig({
  integrations: [preact()],
  // Emit flat files (about.html, not about/index.html) so extensionless URLs
  // resolve cleanly on static hosts that append `.html`.
  build: { format: "file" },
  // The icon is ../assets/icon.svg, the one the app draws: let dev read it.
  vite: { server: { fs: { allow: [".."] } } },
});
