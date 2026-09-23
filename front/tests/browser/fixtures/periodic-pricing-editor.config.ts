import path from "node:path";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import tailwindcss from "@tailwindcss/vite";

const frontRoot = path.resolve(import.meta.dirname, "../../..");
export default defineConfig({
  root: path.join(frontRoot, "tests/browser/fixtures/periodic-pricing-editor"),
  base: "/",
  plugins: [vue(), tailwindcss()],
  resolve: { alias: { "@": path.join(frontRoot, "src") } },
  build: { outDir: process.env.CYDER_SCHEDULE_SMOKE_OUT_DIR, emptyOutDir: true },
});
