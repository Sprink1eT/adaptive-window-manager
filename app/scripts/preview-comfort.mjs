// 只有预览入口导入此虚拟模块。常规构建、测试和首页都不要求安装 Wasm 目标。
import { execFile } from "node:child_process";
import { mkdtemp, readFile, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";

const app = resolve(import.meta.dirname, "..");
const core = "src-tauri/crates/wm-core/src";
const bridge = "scripts/preview-comfort.rs";
const moduleName = "virtual:awm-preview-comfort";

export async function buildComfort(optimize = true) {
  // wm-core 没有运行依赖。直接编译可避免启动 Cargo 工作区及任何平台构建脚本。
  const folder = await mkdtemp(join(tmpdir(), "awm-preview-"));
  const lib = join(folder, "libwm_core.rlib");
  const wasm = join(folder, "comfort.wasm");
  const compile = (...args) => promisify(execFile)("rustc", [
    "--edition=2021", "--target=wasm32-unknown-unknown", "-Cpanic=abort",
    ...(optimize ? ["-Copt-level=s"] : []), ...args,
  ], { cwd: app });
  try {
    await compile("--crate-name=wm_core", "--crate-type=rlib", core + "/lib.rs", "-o", lib);
    await compile("--crate-type=cdylib", "-Cstrip=symbols", "--extern", "wm_core=" + lib, bridge, "-o", wasm);
    return (await readFile(wasm)).toString("base64");
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
}

export const previewComfort = {
  name: "awm-preview-comfort",
  resolveId(id) {
    if (id === moduleName) return "\0" + moduleName;
  },
  async load(id) {
    if (id !== "\0" + moduleName) return;
    this.addWatchFile(join(app, bridge));
    for (const path of await readdir(join(app, core), { recursive: true })) {
      if (path.endsWith(".rs")) this.addWatchFile(join(app, core, path));
    }
    // 开发服务优先缩短首次打开和重编译时间，单文件交付时再压缩体积。
    return `export default "${await buildComfort(!this.meta.watchMode)}";`;
  },
};
