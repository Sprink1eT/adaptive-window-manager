// 独立样片不经过 Tauri 的 dist，也不需要本地服务器或运行时 CDN。
import { readFile, writeFile } from "node:fs/promises";
import { build } from "vite";

const destination = process.argv[2];
if (!destination?.endsWith(".html")) throw Error("请指定新的 HTML 文件路径");
const { output } = (await build({
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    write: false,
    lib: { entry: "src/preview/main.tsx", name: "Preview", formats: ["iife"] },
  },
}))[0];
const js = output.find(asset => asset.type === "chunk").code;
const css = output.find(asset => asset.fileName.endsWith(".css")).source;
const template = await readFile("ui/preview.html", "utf8");
const offline = template.replace("</head>", () => `
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline' 'wasm-unsafe-eval'">
    <style>${css}</style></head>`).replace(/<script .*?<\/script>/,
  () => `<script>${js.replace(/<\/script/gi, "<\\/script")}</script>`);
await writeFile(destination, offline, { flag: "wx" });
