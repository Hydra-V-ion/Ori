import { defineConfig } from "vite";
import { resolve } from "node:path";

// Trois pages HTML = trois fenêtres Tauri (main, spotlight, companion).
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
        companion: resolve(__dirname, "companion.html"),
      },
    },
  },
});
