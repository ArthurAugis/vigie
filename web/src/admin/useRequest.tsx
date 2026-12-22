import { useState } from "react";
import { errorMessage } from "../api";
import { Notice } from "../ui";

export type Reload = () => Promise<void>;

/** Runs a request, then reads the inventory again, while tracking its state and result. */
export function useRequest(reload: Reload) {
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<{ ok: boolean; text: string }>();
  const run = async (request: () => Promise<unknown>, success?: string) => {
    setBusy(true);
    setFeedback(undefined);
    try {
      await request();
      await reload();
      if (success) setFeedback({ ok: true, text: success });
      return true;
    } catch (e) {
      setFeedback({ ok: false, text: errorMessage(e) });
      return false;
    } finally {
      setBusy(false);
    }
  };
  const notice = feedback && <Notice tone={feedback.ok ? "good" : "critical"}>{feedback.text}</Notice>;
  return { busy, notice, run };
}
