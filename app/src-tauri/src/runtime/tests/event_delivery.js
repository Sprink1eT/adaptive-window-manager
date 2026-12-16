// 模拟锁定版 Tauri event/mod.rs 的注册与派发，两个页面都声明 Any 和对方标签。
const vm = require("node:vm");
const received = [];
const views = new Map();
for (const label of ["main", "auto-fit-toast"]) {
  const table = Object.create(null);
  for (const event of ["ipc://undo-state-changed", "ipc://auto-fit-state-changed", "ipc://auto-fit-toast-changed"]) {
    const handlers = table[event] = Object.create(null);
    const targets = [{kind: "Any"}, {kind: "Webview", label: "main"}, {kind: "AnyLabel", label: "auto-fit-toast"}];
    // 模拟已退订但登记项未移除的 Any 监听。
    targets.push({kind: "Any"});
    targets.forEach((target, i) => Object.defineProperty(handlers, i + 1, {value: {target, handlerId: i + 1}}));
  }
  const window = {
    __TAURI_INTERNALS__: {callbacks: new Set([1, 2, 3])},
    __internal_unstable_listeners_object_id__: table,
    __internal_unstable_listeners_function_id__(data, ids) {
      for (const id of ids) {
        const listener = table[data.event][id];
        if (listener) received.push([label, data.event, data.payload, id]);
      }
    },
  };
  views.set(label, vm.createContext({window}));
}
for (const [label, script] of JSON.parse(process.argv[1])) {
  vm.runInContext(script, views.get(label));
}
process.stdout.write(JSON.stringify(received));
