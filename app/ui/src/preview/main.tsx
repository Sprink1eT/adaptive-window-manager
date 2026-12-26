import { useReducer } from "react";
import { initial, simulate } from "./model";
import { createRoot } from "react-dom/client";
import "virtual:awm-theme.css";
import "./shell.css";
import "./stage.css";
import { previewPalette } from "../../tokens";
import { Shell } from "./Shell";

for (const [key, value] of Object.entries(previewPalette)) {
  document.documentElement.style.setProperty("--" + key, value);
}
function Preview() {
  const [scene, send] = useReducer(simulate, initial);
  return <Shell scene={scene} send={send}/>;
}

createRoot(document.getElementById("root")!).render(<Preview/>);
