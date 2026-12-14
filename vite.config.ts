import { defineConfig } from "vite";
import development from "./src-tauri/tauri.dev.conf.json";

const devUrl = new URL(development.build.devUrl);

export default defineConfig({
  server: {
    host: devUrl.hostname,
    port: Number(devUrl.port),
    strictPort: true,
    headers: {
      "Content-Security-Policy": development.app.security.devCsp,
    },
  },
});
