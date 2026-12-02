import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Assets are served relative to the node's static root, so use a relative base.
export default defineConfig({
  base: "./",
  plugins: [react()],
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
  server: {
    port: 5199,
    proxy: {
      "/api": "http://localhost:8787",
    },
  },
});
