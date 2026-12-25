import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

// The running nit that `mise dev:ui` forwards the page's requests to, and the name it answers a
// page at (`address` in `crates/nit/src/daemon.rs`): any other host is sent on to that one.
const port = process.env.NIT_PORT ?? 5486;
const api = `http://127.0.0.1:${port}`;

/** nit's per-install secret (`crates/nit/src/daemon.rs`): the proxy signs in as you, so the dev page needs no link. */
function signedIn() {
  const data =
    process.env.NIT_DATA_DIR ?? join(process.env.XDG_DATA_HOME ?? join(homedir(), ".local/share"), "nit");
  try {
    return `nit=${readFileSync(join(data, "secret"), "utf8").trim()}`;
  } catch {
    return "";
  }
}

// nit only answers its own host and origin, so the proxy speaks as nit's own page.
const toNit = {
  target: api,
  changeOrigin: true,
  ws: true,
  configure(proxy: { on: (event: string, f: (req: { removeHeader: (h: string) => void; setHeader: (h: string, v: string) => void }) => void) => void }) {
    const asNit = (req: { removeHeader: (h: string) => void; setHeader: (h: string, v: string) => void }) => {
      req.removeHeader("origin");
      req.setHeader("host", `nit.localhost:${port}`);
      req.setHeader("cookie", signedIn());
    };
    proxy.on("proxyReq", asNit);
    proxy.on("proxyReqWs", asNit);
  },
};

/** nit puts the saved theme and settings in the page before first paint; the dev server asks it for the same. */
const bootScript: Plugin = {
  name: "nit:boot",
  apply: "serve",
  transformIndexHtml: () => [{ tag: "script", attrs: { src: "/api/boot.js" }, injectTo: "head" }],
  // The menu bar panel's page, at the address nit serves it.
  configureServer(server) {
    server.middlewares.use((req, _res, next) => {
      if (req.url === "/menubar") req.url = "/menubar.html";
      next();
    });
  },
};

export default defineConfig({
  root: join(import.meta.dirname, "web"),
  plugins: [react({ compiler: true }), tailwindcss(), bootScript],
  // Shiki's grammars are a fallback nit never loads (web/review/no-shiki-langs.ts).
  resolve: { alias: { "shiki/langs": join(import.meta.dirname, "web/review/no-shiki-langs.ts") } },
  // The Rust binary embeds the page from here (crates/nit/src/server.rs).
  build: {
    outDir: join(import.meta.dirname, "dist/ui"),
    emptyOutDir: true,
    sourcemap: true,
    chunkSizeWarningLimit: 4000,
    // Two pages: nit, and the menu bar icon's panel, which loads none of nit's review code.
    rollupOptions: {
      input: [join(import.meta.dirname, "web/index.html"), join(import.meta.dirname, "web/menubar.html")],
    },
  },
  worker: { format: "es" },
  server: {
    // A review's requests (/r/<id>/api/…), the Launchpad's (/api/…), and the page's settings.
    proxy: { "^/r/[^/]+/(api|mcp)/": toNit, "/api/": toNit, "/auth/": toNit },
  },
});
