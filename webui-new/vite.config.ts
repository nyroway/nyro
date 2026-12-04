import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "path";

const devGateway = "http://127.0.0.1:19530";

export default defineConfig({
  plugins: [react()],
  base: "/console/",
  publicDir: false,
  define: { "import.meta.env.DEV_GATEWAY_ORIGIN": JSON.stringify(devGateway) },
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  server: {
    host: "127.0.0.1",
    proxy: {
      "/console/api/v1": { target: devGateway },
      "^/(v1|v1beta|mcp)(/|$)": { target: devGateway },
    },
  },
});
