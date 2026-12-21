import { useEffect, useRef, useState } from "react";
import type { IpcClient } from "./ipc";
import type { Settings } from "./ipc/types";

interface Props {
  client: IpcClient;
  settings: Settings;
  onComplete: (settings: Settings) => void;
}

export function OnboardingDialog({ client, settings, onComplete }: Props) {
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const keepClosed = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!saving) keepClosed.current?.focus();
  }, [saving]);

  const choose = async (autoFitOnboarding: "enabled" | "kept_off") => {
    if (saving) return;
    setSaving(true);
    setFailed(false);
    try {
      const response = await client.setSettings({ settings: { ...settings, autoFitOnboarding } });
      // 旧后端会忽略未知字段，必须用回读值确认选择。
      if (response.settings.autoFitOnboarding === autoFitOnboarding) {
        onComplete(response.settings);
      } else {
        setFailed(true);
      }
    } catch {
      setFailed(true);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="onboarding-backdrop" role="presentation">
      <section className="onboarding-dialog" role="dialog" aria-modal="true" aria-labelledby="onboarding-title">
        <h2 className="page-title" id="onboarding-title">欢迎使用适窗</h2>
        <p>要为新窗口自动调整大小和位置吗？</p>
        <p className="card-body">适窗只调整新打开的窗口，不读取窗口内容。调整后可以撤销。</p>
        <p className="card-hint">自动适配默认关闭，之后可以在托盘菜单中更改。</p>
        {failed && <p role="alert" className="card-error">未能确认这次选择，请重试。</p>}
        <div className="onboarding-actions">
          <button className="button button--secondary" type="button" disabled={saving} onClick={() => void choose("enabled")}>
            启用自动适配
          </button>
          <button className="button button--primary" ref={keepClosed} type="button" disabled={saving} onClick={() => void choose("kept_off")}>
            保持关闭
          </button>
        </div>
      </section>
    </div>
  );
}
