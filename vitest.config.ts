// Frontend unit tests (pnpm test:web): plain logic in src/, no browser or Tauri needed. A test that needs the DOM says
// so with a `// @vitest-environment jsdom` line at the top.
import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["src/**/*.test.ts"],
    environment: "node",
  },
});
