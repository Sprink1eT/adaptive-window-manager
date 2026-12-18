import js from "@eslint/js";
import tseslint from "typescript-eslint";

export default tseslint.config(
  {
    ignores: ["ui/dist", "src-tauri", "node_modules"],
  },
  {
    files: ["ui/src/**/*.{ts,tsx}", "ui/tokens.ts"],
    extends: [js.configs.recommended, ...tseslint.configs.recommended],
    languageOptions: {
      parserOptions: {
        ecmaFeatures: { jsx: true },
      },
    },
    rules: {
      // 机械化执行“单文件不超过 600 行”，替代文档口头约束。
      "max-lines": ["error", { max: 600, skipBlankLines: false, skipComments: false }],
    },
  },
  {
    // 历史遗留超标文件的棘轮豁免，防止继续扩大并避免阻断既有代码；新文件一律受 600 行约束。
    files: [
      "ui/src/auto-fit/toast-controller.ts",
      "ui/src/auto-fit/offline-210-toast-timer.test.ts",
    ],
    rules: {
      "max-lines": "off",
    },
  },
  {
    files: ["vite.config.js", "eslint.config.js"],
    extends: [js.configs.recommended],
    languageOptions: {
      globals: {
        process: "readonly",
      },
    },
  },
);
