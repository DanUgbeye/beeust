const api = globalThis.browser ?? globalThis.chrome;
const HOST = "dev.beeust.spike";

async function ping() {
  try {
    const res = await api.runtime.sendNativeMessage(HOST, { ping: Date.now() });
    console.log("[beeust-spike] OK", JSON.stringify(res));
    return res;
  } catch (e) {
    console.error("[beeust-spike] FAIL", e?.message ?? e);
  }
}

api.runtime.onInstalled.addListener(ping);
api.runtime.onStartup.addListener(ping);
api.action?.onClicked.addListener(ping);
ping();
