import { useReducer } from "react";
import { createRoot } from "react-dom/client";
import "virtual:awm-theme.css";
import binary from "virtual:awm-preview-comfort";
import "./shell.css";
import "./setup.css";
import "./group.css";
import "./stage.css";
import "./files.css";
import "./trip.css";
import "./signal.css";
import "./glass.css";
import { previewPalette } from "../../tokens";
import { loadComfort } from "./comfort";
import { simulator } from "./model";
import { Shell } from "./Shell";

for (const [key, value] of Object.entries(previewPalette)) {
  document.documentElement.style.setProperty("--" + key, value);
}
function Preview({ initial, simulate }: ReturnType<typeof simulator>) {
  const [scene, send] = useReducer(simulate, initial);
  return <Shell scene={scene} send={send}/>;
}

const root = createRoot(document.getElementById("root")!);
loadComfort(binary).then(evaluate => {
  root.render(<Preview {...simulator(evaluate)}/>);
}).catch(() => {
  root.render(<p role="alert">无法计算窗口建议，请使用支持 WebAssembly 的浏览器打开预览。</p>);
});
