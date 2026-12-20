import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

// The frontend lives in ./ui; the Tauri host loads ./dist.
export default defineConfig({
  root: "ui",
  clearScreen: false,
  plugins: [tailwindcss(), svelte()],
  server: { port: 1420, strictPort: true },
  build: { outDir: "../dist", emptyOutDir: true, target: "es2022", chunkSizeWarningLimit: 600 },
});
