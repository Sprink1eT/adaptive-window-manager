import { useEffect, useRef, useState } from "react";
import type { IpcClient } from "./ipc";
import type { Settings } from "./ipc/types";

export function OnboardingDialog({ client, settings, onComplete }: { client: IpcClient; settings: Settings; onComplete: (settings: Settings) => void }) {
  const [saving, setSaving] = useState(false);
  const keepClosed = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    keepClosed.current?.focus();
  }, []);

  const choose = async (autoFitOnboarding: "enabled" | "kept_off") => {
    setSaving(true);
    try {
      const response = await client.setSettings({ settings: { ...settings, autoFitOnboarding } });
      onComplete(response.settings);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="onboarding-backdrop" role="presentation">
      <section className="onboarding-dialog" role="dialog" aria-modal="true" aria-labelledby="onboarding-title">
        <h2 id="onboarding-title">欢迎使用适窗</h2>
        <p>自动适配只处理新窗口，不读取窗口内容，并且可以撤销。</p>
        <div className="onboarding-actions">
          <button type="button" disabled={saving} onClick={() => void choose("enabled")}>
            启用自动适配
          </button>
          <button ref={keepClosed} type="button" disabled={saving} onClick={() => void choose("kept_off")}>
            保持关闭
          </button>
        </div>
      </section>
    </div>
  );
}
