import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes("/node_modules/@xyflow/") || id.includes("/node_modules/d3-")) return "canvas";
          if (id.includes("/node_modules/react-dom/") || id.includes("/node_modules/react/")) return "react";
          if (id.includes("/node_modules/uplot/")) return "charts";
        },
      },
    },
  },
  server: {
    port: 5173,
    proxy: {
      "/api": "http://127.0.0.1:3001",
      "/ws": { target: "ws://127.0.0.1:3001", ws: true },
    },
  },
});
