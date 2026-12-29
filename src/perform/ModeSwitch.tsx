/**
 * LIBRARY | PERFORM, in the top bar. A connected controller lights a dot on
 * PERFORM as an offer; nothing but a press or the key ever switches.
 */
import { useTranslation } from "@/i18n";
import { runCommand } from "@/lib/commands";
import { useController } from "./connection";
import styles from "./ModeSwitch.module.css";

export function ModeSwitch({ performing }: { performing: boolean }) {
  const t = useTranslation();
  const controller = useController();
  const offered = controller !== null && !performing;
  const switchTo = (perform: boolean) => {
    if (perform !== performing) runCommand("togglePerformMode");
  };
  return (
    <div className={styles.switch} role="group" aria-label={t("Mode")}>
      <button type="button" className={styles.side} aria-pressed={!performing} onClick={() => switchTo(false)}>
        {t("LIBRARY")}
      </button>
      <button
        type="button"
        className={styles.side}
        aria-pressed={performing}
        title={offered ? t("{name} is connected. Switch to PERFORM to play with it.", { name: controller }) : undefined}
        onClick={() => switchTo(true)}
      >
        {t("PERFORM")}
        {offered ? <span className={styles.offer} data-testid="controller-offer" aria-hidden /> : null}
      </button>
    </div>
  );
}
