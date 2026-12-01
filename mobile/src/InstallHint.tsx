import { useState } from "react";
import { Share, EllipsisVertical, X } from "lucide-react";
import {
  dismissHint, installPlatform, isHintDismissed, isStandalone, shouldShowInstallHint,
} from "./lib/install";

/** A one-time tip on phones: add the remote to the home screen so it opens like an app. */
export default function InstallHint() {
  const [platform] = useState(() => installPlatform(navigator.userAgent, navigator.maxTouchPoints ?? 0));
  const [visible, setVisible] = useState(() =>
    shouldShowInstallHint({ platform, standalone: isStandalone(), dismissed: isHintDismissed() }),
  );
  if (!visible) return null;

  const close = () => {
    dismissHint();
    setVisible(false);
  };

  return (
    <div className="install-hint" role="note">
      <div className="install-hint-text">
        <strong>Open it like an app</strong>
        {platform === "ios" ? (
          <span>
            Tap <Share size={14} className="install-hint-icon" aria-label="Share" /> then{" "}
            <b>Add to Home Screen</b>.
          </span>
        ) : (
          <span>
            Tap <EllipsisVertical size={14} className="install-hint-icon" aria-label="the menu" /> then{" "}
            <b>Add to Home screen</b>.
          </span>
        )}
      </div>
      <button id="btn-install-hint-close" className="install-hint-close" aria-label="Hide this tip" onClick={close}>
        <X size={18} />
      </button>
    </div>
  );
}
