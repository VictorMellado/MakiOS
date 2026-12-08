import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// En desarrollo, la API de makid se sirve a través del proxy de Vite.
// MAKID_URL permite apuntar a otro makid (p. ej. el contenedor de pruebas).
const makid = process.env.MAKID_URL ?? "http://127.0.0.1:7878";

export default defineConfig({
  plugins: [react()],
  build: { target: "es2022" },
  server: {
    proxy: {
      "/api": { target: makid, ws: true, changeOrigin: true },
    },
  },
});
