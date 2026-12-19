import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";

it("系统减少动画用同等优先级的后置规则停用运行中的倒计时", () => {
  const css = readFileSync(join(__dirname, "..", "styles.css"), "utf8");
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  const rules = Array.from(sheet.cssRules);
  const runningSelector = '.toast-countdown__fill[data-running="true"]';
  const runningIndex = rules.findIndex(
    (rule) =>
      rule instanceof CSSStyleRule &&
      rule.selectorText === runningSelector &&
      rule.style.getPropertyValue("animation").startsWith("toast-countdown "),
  );
  expect(runningIndex).toBeGreaterThanOrEqual(0);

  const systemOverride = rules.slice(runningIndex + 1).some(
    (rule) =>
      rule instanceof CSSMediaRule &&
      rule.conditionText === "(prefers-reduced-motion: reduce)" &&
      Array.from(rule.cssRules).some(
        (nested) =>
          nested instanceof CSSStyleRule &&
          nested.selectorText.split(",").some((selector) => selector.trim() === runningSelector) &&
          nested.style.getPropertyValue("animation") === "none",
      ),
  );
  expect(systemOverride).toBe(true);
});
