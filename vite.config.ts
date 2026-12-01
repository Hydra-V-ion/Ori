import { defineConfig } from "vite";
import { resolve } from "node:path";

// Deux pages HTML = deux fenêtres Tauri (main + spotlight).
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // Évite le EBUSY sous Windows : Vite ne doit pas surveiller les artefacts Rust.
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "es2021",
    rollupOptions: {
      input: {
        main: resolve(__dirname, "index.html"),
        spotlight: resolve(__dirname, "spotlight.html"),
      },
    },
  },
});
