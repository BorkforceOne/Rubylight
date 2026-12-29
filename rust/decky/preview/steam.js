/** Steam controls and a local-only, mutable fake host for the built panel. */
(() => {
  const h = React.createElement;
  window.SP_REACT = React;
  window.SP_REACTDOM = ReactDOM;
  window.SP_JSX = {
    Fragment: React.Fragment,
    jsx: (type, props, key) => h(type, { ...props, key }),
    jsxs: (type, { children, ...props }, key) => h(type, { ...props, key }, ...children),
  };
  window.DFL = {
    PanelSection: ({ title, children }) => h("section", null, title && h("h2", null, title), children),
    PanelSectionRow: React.forwardRef(({ children }, ref) => h("div", { className: "row", ref }, children)),
    Field: ({ label, description, focusable }) => h("div", { tabIndex: focusable ? 0 : undefined },
      label, h("div", { className: "desc" }, description)),
    ButtonItem: ({ children, disabled, onClick }) => h("button", { disabled, onClick }, children),
    TextField: ({ label, value, onChange, bIsPassword }) =>
      h("label", null, label, h("input", { value, onChange, type: bIsPassword ? "password" : "text" })),
    useQuickAccessVisible: () => true,
  };
  const scene = location.hash.slice(1);
  let unit = { missing: "missing", stopped: "inactive" }[scene] || "active";
  let signed = scene === "live" || scene === "pair";
  let live = scene === "live";
  let paired = false;
  const answers = {
    get_state: () => ({
      unit, port: 47990, auth: unit !== "active" ? "offline" : signed ? "signed" : "login",
      host: "Living room", app: live ? "Amber Harbor" : "", version: "Preview",
      addresses: ["192.0.2.7", "2001:db8::7"],
      devices: [{ name: "Study", uuid: "a", connected: live, enabled: true },
        ...(paired ? [{ name: "Sofa", uuid: "b", enabled: true }] : [])],
      streams: live ? [{ uuid: "a", device_name: "Study", width: 1920, height: 1080,
        fps: 90, video_format: 1, encoder_bitrate_kbps: 30000, encoder: "VA-API", hdr: true }] : [],
      pending: paired || scene === "live" ? [] : [{ uniqueid: "b", request_id: "1", name: "Sofa", address: "192.0.2.8" }],
    }),
    login: () => { signed = true; },
    logout: () => { signed = false; },
    approve: () => { paired = true; },
    disconnect: () => { live = false; },
    control: action => { unit = action === "stop" ? "inactive" : "active"; live = false; },
    // Deliberately non-scannable, expires quickly for testing.
    pairing_qr: () => ({ seconds: 10, codes: ["192.0.2.7", "2001:db8::7"].map(address => ({
      address, size: 33, path: "M4 4h8v8H4z M21 4h8v8h-8z M4 21h8v8H4z M14 14h5v5h-5z M21 21h4v4h-4z",
    })) }),
  };
  window.__DECKY_SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED_deckyLoaderAPIInit = {
    connect: version => ({
      _version: version, callable: name => async (...args) => ({ ok: true, ...answers[name](...args) }),
    }),
  };
  window.showPlugin = plugin => {
    if (scene) {
      const root = document.body.appendChild(document.createElement("main"));
      ReactDOM.createRoot(root).render(plugin().content);
      return;
    }
    const scenes = { live: "Streaming", pair: "Pairing", stopped: "Stopped", missing: "Before installation" };
    document.body.appendChild(document.createElement("h1")).textContent = "Rubylight · Quick Access";
    document.body.appendChild(document.createElement("p")).textContent =
      "Offline preview. Use made-up credentials and any four digits. The sample code expires after 10 seconds.";
    const grid = document.body.appendChild(document.createElement("article"));
    for (const [name, title] of Object.entries(scenes)) {
      const figure = grid.appendChild(document.createElement("figure"));
      figure.appendChild(document.createElement("figcaption")).textContent = title;
      const frame = figure.appendChild(document.createElement("iframe"));
      frame.title = title;
      frame.src = location.href.split("#")[0] + "#" + name;
    }
  };
})();
