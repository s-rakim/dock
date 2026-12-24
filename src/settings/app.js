"use strict";
const host = window.chrome.webview;
const send = (cmd, more) => host.postMessage(JSON.stringify({ cmd, ...more }));
const $ = (q, from = document) => from.querySelector(q);

/** Everything the dock told us. */
const state = { config: null, accent: "#0a84ff", login: false, fahrenheit: false, on_bar: [], icons: [], images: new Map() };
let page = "icons", chosen = null, problem = "", armed = 0;
/** The city search: nothing yet, "…" while looking, a list, or what went wrong. */
let cities = null;
/** The search for a new version: nothing yet, "…" while busy, a version, or how it ended. */
let update = { text: "" };

const COLORS = ["#ffffff", "#3a3a3c", "#ff453a", "#ff9f0a", "#ffd60a", "#30d158", "#40c8e0", "#0a84ff", "#bf5af2", "#ff375f"];
// Section icons in the manner of Muelle's: a white glyph on a lit tile.
const PAGES = {
  icons: ["Icons", ["#ff6b8f", "#e0245e"], '<rect x="6" y="6" width="5" height="5" rx="1.4"/><rect x="13" y="6" width="5" height="5" rx="1.4"/><rect x="6" y="13" width="5" height="5" rx="1.4"/><rect x="13" y="13" width="5" height="5" rx="1.4" opacity=".55"/>'],
  dock: ["Dock", ["#4aa3ff", "#0a6cf0"], '<rect x="4" y="14.5" width="16" height="5" rx="1.6" opacity=".55"/><rect x="6" y="10.5" width="3.4" height="3.4" rx=".9"/><rect x="10.3" y="10.5" width="3.4" height="3.4" rx=".9"/><rect x="14.6" y="10.5" width="3.4" height="3.4" rx=".9"/>'],
  bar: ["Menu Bar", ["#5b6270", "#2f3440"], '<rect x="4" y="5.500" width="16" height="13" rx="2" opacity=".45"/><rect x="4" y="5.500" width="16" height="4" rx="1.600"/><rect x="9" y="6.400" width="6" height="2.200" rx="1.100" fill="#2f3440"/>'],
  windows: ["Windows", ["#b57bff", "#7d3ff0"], '<rect x="4.500" y="5.500" width="11" height="8.500" rx="1.400" opacity=".55"/><rect x="8.500" y="9.500" width="11" height="9" rx="1.400"/><rect x="8.500" y="9.500" width="11" height="2.200" rx="1" fill="#000" opacity=".18"/>'],
  weather: ["Weather", ["#51aee9", "#2770d3"], '<circle cx="15" cy="9" r="3.600" fill="#ffd60a"/><path d="M8.300 18a3.300 3.300 0 0 1-.4-6.570 4.300 4.300 0 0 1 8.200 1.020A2.800 2.800 0 0 1 15.900 18z"/>'],
  general: ["General", ["#a1a1a6", "#6e6e73"], '<path fill-rule="evenodd" d="M10.700 4.500h2.600l.5 2.100 1.300.55 1.850-1.130 1.830 1.830-1.130 1.850.55 1.300 2.100.5v2.600l-2.100.5-.55 1.300 1.130 1.850-1.830 1.830-1.850-1.130-1.300.55-.5 2.100h-2.600l-.5-2.100-1.300-.55-1.850 1.130-1.830-1.830 1.130-1.850-.55-1.300-2.100-.5v-2.600l2.100-.5.55-1.300-1.130-1.850 1.830-1.830 1.850 1.130 1.300-.55zM12 9.300a2.700 2.700 0 1 0 0 5.400 2.700 2.700 0 0 0 0-5.400z" transform="translate(.3 .3) scale(.975)"/>'],
};

/** h("div.card", {onclick}, child, …): an element. */
function h(tag, props, ...children) {
  const [name, ...classes] = tag.split(".");
  const el = document.createElement(name);
  if (classes.length) el.className = classes.join(" ");
  for (const [k, v] of Object.entries(props ?? {})) {
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "style" || k === "innerHTML" || k === "value" || k === "checked") k === "style" ? (el.style.cssText = v) : (el[k] = v);
    else if (v !== undefined && v !== false && v !== null) el.setAttribute(k, v === true ? "" : v);
  }
  el.append(...children.flat().filter((c) => c != null && c !== false));
  return el;
}

// ---- Pictures ---------------------------------------------------------------

/** An icon exactly as the dock draws it. */
function pic(image) {
  const box = h("span.pic", { "aria-hidden": "true" });
  if (!image) return box;
  const canvas = h("canvas", { width: image.side, height: image.side });
  canvas.getContext("2d").putImageData(new ImageData(image.pixels, image.side), 0, 0);
  box.append(canvas);
  // Writing goes where the dock puts it: shares of the tile, a tenth in from the edge.
  for (const t of image.text) box.append(h("b", { style: `top:${(t.y + 0.1) / 1.2 * 100}%;font-size:${t.size / 1.2 * 100}cqw;font-weight:${t.weight};color:${t.ink}${t.halo ? ";text-shadow:0 .02em .08em rgba(0,0,0,.55)" : ""}` }, t.text));
  return box;
}

const picOf = (key) => {
  const p = pic(state.images.get(key));
  p.dataset.key = key;
  return p;
};

function decode({ side, data, text }) {
  const bytes = atob(data), pixels = new Uint8ClampedArray(bytes.length);
  for (let i = 0; i < bytes.length; i++) pixels[i] = bytes.charCodeAt(i);
  return { side, pixels, text };
}

/** Any picture the browser can read, as a PNG no larger than it needs to be. */
async function toPng(file) {
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const w = img.naturalWidth || 512, h0 = img.naturalHeight || 512, vector = file.type === "image/svg+xml";
    const k = vector ? 512 / Math.max(w, h0) : Math.min(1, 512 / Math.max(w, h0));
    const canvas = h("canvas", { width: Math.max(1, Math.round(w * k)), height: Math.max(1, Math.round(h0 * k)) });
    const c = canvas.getContext("2d");
    c.imageSmoothingQuality = "high";
    c.drawImage(img, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/png").split(",")[1];
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function usePicture(key, file) {
  problem = "";
  try {
    send("picture", { key, data: await toPng(file) });
  } catch {
    problem = `${file.name} isn't a picture that can be read.`;
  }
  chosen = key;
  render();
}

// ---- Changing things ----------------------------------------------------------

/** Applies at once on screen; the dock follows a moment later. */
let waiting = null, timer = 0;
function set(patch, soon = false) {
  Object.assign(state.config, patch);
  waiting = { ...waiting, ...patch };
  clearTimeout(timer);
  timer = setTimeout(() => { send("set", { patch: waiting }); waiting = null; }, soon ? 40 : 0);
}

function setIcon(key, patch) {
  state.config.icon[key] = { ...state.config.icon[key], ...patch };
  send("icon", { key, patch });
}

const changed = (key) => Object.values(state.config.icon[key] ?? {}).some(Boolean);

// ---- Controls --------------------------------------------------------------------

const card = (title, ...rows) => h("section", { "aria-label": title }, title && h("h2.card-title", {}, title), h("div.card", {}, rows));

const row = (label, hint, ...control) =>
  h("div.row", {}, h("div.row-text", {}, h("span", {}, label), hint && h("span.row-hint", {}, hint)), h("div.row-control", {}, control));

const sub = (open, ...rows) => h("div.row-sub", { "data-open": String(open), inert: !open }, h("div", {}, rows));

function toggle(label, on, change) {
  const b = h("button.toggle", { role: "switch", "aria-label": label, "aria-checked": String(on), onclick: () => {
    on = !on;
    b.setAttribute("aria-checked", String(on));
    change(on);
  } }, h("i"));
  return b;
}

function slider(label, value, min, max, unit, change) {
  const out = h("output", {}), track = h("div.slider-track");
  const show = (v) => { out.textContent = `${v} ${unit}`; track.style.setProperty("--ratio", (v - min) / (max - min)); };
  const input = h("input", { type: "range", min, max, "aria-label": label, oninput: () => { show(+input.value); change(+input.value); } });
  input.value = value;
  track.append(h("span.slider-ticks", {}, Array.from({ length: 11 }, () => h("i"))), input);
  show(Math.round(value));
  return h("div.slider", {}, track, out);
}

function choices(label, value, options, change) {
  return h("fieldset.visual", {}, h("legend", {}, label),
    h("div.choices", { style: `grid-template-columns: repeat(${options.length}, minmax(0, 1fr))` }, options.map(([id, name, preview]) =>
      h("label.choice", {},
        h("input", { type: "radio", name: label, value: id, checked: id === value, onchange: () => change(id) }),
        h("span", {}, h("span.preview", { "aria-hidden": "true" }, preview), name)))));
}

/** Colors to pick from. `value` is one of them, another one, or a word in `words`. */
function swatches(value, words, change) {
  const own = value.startsWith("#") && !COLORS.includes(value);
  return h("div.swatches", {},
    Object.entries(words).map(([v, name]) => h("button.push", { "aria-pressed": String(v === value), onclick: () => change(v) }, name)),
    COLORS.map((c) => h("button.swatch", { "aria-label": c, "aria-pressed": String(c === value), style: `background:${c}`, onclick: () => change(c) })),
    h("input.swatch", { type: "color", title: "Another color", "aria-label": "Another color", "aria-pressed": String(own), value: own ? value : state.accent, onchange: (e) => change(e.target.value) }));
}

// ---- Pages -------------------------------------------------------------------------

/** A few little window previews over the dock. */
const peek = (n) => h("span.peek", {}, Array.from({ length: n }, () => h("i")));
let lastQuery = "";

const mini = (more) => h("span.mini", more, h("i"), h("i"), h("i"), h("i"));
const screen = (more, ...inside) => h("span.screen", more, inside);

const views = {
  icons(c) {
    const sample = (...keys) => h("span.preview-icons", {}, keys.map(picOf));
    const count = Object.keys(c.icon).filter(changed).length;
    return [
      card("Style",
        choices("All icons", c.icon_style, [["original", "Original"], ["logos", "Logos Only"], ["light", "Light"], ["vivid", "Vivid"], ["dark", "Dark"], ["tinted", "Tinted"]]
          .map(([id, name]) => [id, name, sample(`${id}:0`, `${id}:1`)]), (icon_style) => { set({ icon_style }); render(); }),
        sub(c.icon_style === "tinted", row("Tint", null, swatches(c.tint, { "": "Windows accent" }, (tint) => { set({ tint }); render(); }))),
        row("Tile size", null,
          slider("Tile size", c.tile_scale, 75, 125, "%", (tile_scale) => set({ tile_scale }, true)))),
      card("Start, File Explorer and Settings",
        h("div.pair", {},
          choices("Start", c.start_icon, [["tile", "Tile"], ["logo", "Logo"], ["grid", "Grid"]].map(([id, name]) => [id, name, sample(`start:${id}`)]), (start_icon) => { set({ start_icon }); }),
          state.images.has("explorer:true") && choices("File Explorer", String(c.finder), [["false", "Windows"], ["true", "Finder"]].map(([id, name]) => [id, name, sample(`explorer:${id}`)]), (v) => set({ finder: v === "true" }))),
        choices("Settings", c.controls_icon, [["gear", "Gear"], ["switches", "Control Center"]].map(([id, name]) => [id, name, sample(`controls:${id}`)]), (controls_icon) => { set({ controls_icon }); render(); }),
        row(c.controls_icon === "gear" ? "Opens Windows Settings." : "Opens Quick Settings, or the Action Center on Windows 10.")),
      card("One by one",
        h("div.icons", {}, state.icons.map((i) => {
          const b = h("button.icon", { "aria-pressed": String(i.key === chosen), "data-changed": changed(i.key), title: i.name,
            onclick: () => { chosen = i.key === chosen ? null : i.key; problem = ""; render(); },
            ondragover: (e) => { e.preventDefault(); b.classList.add("drop"); },
            ondragleave: () => b.classList.remove("drop"),
            ondrop: (e) => { e.preventDefault(); b.classList.remove("drop"); if (e.dataTransfer.files[0]) usePicture(i.key, e.dataTransfer.files[0]); },
          }, picOf(i.key), h("span", {}, c.icon[i.key]?.name || i.name));
          return b;
        })),
        editor(c),
        row(count ? `${count} changed` : "Pick an icon to change it, or drop a picture on it.", null,
          h("button.push", { disabled: !count, onclick: () => { state.config.icon = {}; send("reset-icons"); render(); } }, "Reset All"))),
    ];
  },

  dock(c) {
    const own = [["launchpad", "Start", "launchpad"], ["control_center", c.controls_icon === "gear" ? "Settings" : "Control Center", "control-center"], ["weather", "Weather", "weather"], ["calendar", "Calendar", "calendar"], ["recycle_bin", "Recycle Bin", "recycle-bin"]];
    return [
      card("Appearance",
        choices("Theme", c.theme, [
          ["auto", "Automatic", screen({ "data-half": true }, h("span.win"), mini(), mini({ "data-dark": true }))],
          ["light", "Light", screen({}, h("span.win"), mini())],
          ["dark", "Dark", screen({}, h("span.win"), mini({ "data-dark": true }))],
        ], (theme) => set({ theme })),
        choices("Background", c.background, [
          ["liquid", "Liquid Glass", screen({ "data-lines": true }, mini({ "data-look": "liquid" }))],
          ["frosted", "Frosted", screen({ "data-lines": true }, mini({ "data-look": "frosted" }))],
          ["none", "None, just the icons", screen({ "data-lines": true }, mini({ "data-look": "none" }))],
        ], (background) => set({ background })),
        row("Size", null, slider("Size", c.size, 24, 96, "px", (size) => {
          set({ size, zoomed: Math.max(c.zoomed, size) }, true);
          const z = $("#zoomed"); if (z && +$("input", z).value < size) z.replaceChildren(zoomed(c));
        })),
        row("Magnification", "Icons grow as the pointer passes over them.", toggle("Magnification", c.magnify, (magnify) => { set({ magnify }); $("#magnified").dataset.open = magnify; $("#magnified").inert = !magnify; })),
        Object.assign(sub(c.magnify, row("Magnified size", null, h("div", { id: "zoomed" }, zoomed(c)))), { id: "magnified" }),
        choices("Spacing", c.spacing, [["compact", "Compact", 2], ["normal", "Normal", 5], ["spacious", "Spacious", 10]]
          .map(([id, name, gap]) => [id, name, h("span.mini.spacing", { style: `gap:${gap}px` }, h("i"), h("i"), h("i"), h("i"))]), (spacing) => set({ spacing })),
        row("Distance from the edge", null, slider("Distance from the edge", c.edge_gap, 0, 32, "px", (edge_gap) => set({ edge_gap }, true)))),
      card("Also on the dock",
        h("fieldset.visual", { "aria-label": "Also on the dock" }, h("div.tiles", {}, own.map(([field, name, key]) => {
          const b = h("button.tile", { role: "switch", "aria-checked": String(c[field]), onclick: () => {
            set({ [field]: !c[field] });
            b.setAttribute("aria-checked", String(c[field]));
          } }, picOf(key), name);
          return b;
        })))),
    ];
  },

  bar(c) {
    const part = (field, name, hint) => row(name, hint, toggle(name, c[field], (on) => set({ [field]: on })));
    return [
      card("",
        row("Show the menu bar", "Along the top of the screen. Windows' own things open from it, now that the taskbar is gone.",
          toggle("Show the menu bar", c.menu_bar, (menu_bar) => { set({ menu_bar }); render(); }))),
      c.menu_bar && card("Looks",
        row("Height", "Or drag its lower edge.", slider("Height", c.bar_height, 22, 64, "px", (bar_height) => set({ bar_height }, true))),
        part("island", "Island", "Shows what is playing, and changes of volume and power. Click it to open it.")),
      c.menu_bar && card("On the bar",
        part("bar_app", "The app you are in", "With its menu."),
        part("bar_hidden", "Hidden apps", "Those that live next to the clock on a taskbar."),
        part("bar_weather", "Weather", c.place ? "Click for the forecast." : "Choose a place under Weather first."),
        part("bar_search", "Search", "Opens Windows Search."),
        part("bar_controls", "Control Center", "Opens Quick Settings, or the Action Center on Windows 10."),
        part("bar_status", "Wi-Fi, sound and battery", "Click one to change it."),
        part("bar_clock", "Date and time", "Click for notifications and the calendar.")),
      c.menu_bar && state.icons.some((i) => i.app) && card("Your apps",
        h("div.icons", {}, state.icons.filter((i) => i.app).map((i) => h("button.icon", {
          "aria-pressed": String(state.on_bar.includes(i.key)), title: i.name, onclick: () => send("bar-pin", { key: i.key }),
        }, picOf(i.key), h("span", {}, c.icon[i.key]?.name || i.name)))),
        row("Click an app to put it on the bar, or take it off.", "On the dock, right-click it instead.")),
    ];
  },

  windows: (c) => [
    card("Hiding", choices("The dock", c.hiding, [
      ["never", "Stays in view", screen({}, h("span.win"), mini())],
      ["smart", "Makes way for windows", screen({}, h("span.win.low"), mini({ "data-away": true }))],
      ["always", "Hides until you need it", screen({}, h("span.win"), mini({ "data-away": true }))],
    ], (hiding) => set({ hiding })),
      row("Over fullscreen apps", "Push the pointer against the bottom edge for a moment, and the dock comes up there too.",
        toggle("Over fullscreen apps", c.over_fullscreen, (over_fullscreen) => set({ over_fullscreen })))),
    card("Previews", choices("Rest the pointer on an app to see its windows", c.previews, [
      ["always", "Every app", screen({}, peek(1), mini())],
      ["several", "Only with several windows", screen({}, peek(3), mini())],
      ["never", "Never", screen({}, h("span.name"), mini())],
    ], (previews) => set({ previews }))),
    card("Apps",
      row("Minimize on click", "Clicking the app you are in puts it away.", toggle("Minimize on click", c.click_minimizes, (click_minimizes) => set({ click_minimizes }))),
      row("Animate opening apps", "Icons hop while an app starts, or when it wants attention.", toggle("Animate opening apps", c.bounce, (bounce) => set({ bounce }))),
      row("Mark running apps", "With a dot under the icon.", toggle("Mark running apps", c.running_dots, (running_dots) => set({ running_dots })))),
  ],

  weather(c) {
    const place = c.place, list = Array.isArray(cities) ? cities : [];
    const query = h("input.text", { type: "search", placeholder: "City", maxlength: 80, spellcheck: "false", "aria-label": "City", value: lastQuery });
    return [
      card("",
        row("Show the weather on the dock", null, toggle("Show the weather on the dock", c.weather, (weather) => { set({ weather }); render(); })),
        sub(c.weather, row("Place", place ? place.name : "Choose one to see its weather. Until then nothing is looked up.",
          h("form", { onsubmit: (e) => {
            e.preventDefault();
            lastQuery = query.value.trim();
            if (lastQuery.length > 1) { cities = "…"; send("cities", { query: lastQuery }); render(); }
          } }, query, h("button.push", {}, "Search")),
          h("button.push", { onclick: () => { cities = "…"; send("locate"); render(); } }, "Use My Location")),
          typeof cities === "string" && h("div.row.note", { role: "status" }, cities === "…" ? "Looking…" : cities),
          list.length > 0 && h("div.found", { role: "listbox", "aria-label": "Places found" }, list.map((p) =>
            h("button", { role: "option", onclick: () => { cities = null; lastQuery = ""; set({ place: p }); render(); } }, p.name)))),
        sub(c.weather, row("Temperature", null, h("div.segments", { role: "radiogroup", "aria-label": "Temperature" },
          [["celsius", "°C"], ["fahrenheit", "°F"]].map(([id, name]) => {
            const now = c.degrees === "auto" ? (state.fahrenheit ? "fahrenheit" : "celsius") : c.degrees;
            return h("label", {}, h("input", { type: "radio", name: "degrees", checked: id === now, onchange: () => set({ degrees: id }) }), h("span", {}, name));
          }))))),
      h("p.note", {}, "Forecasts by Open-Meteo.com, which sees what you search for and the place you choose, to about a kilometer."),
    ];
  },

  general: () => [
    card("", row("Open at login", "So the dock is there when you start your computer.", toggle("Open at login", state.login, (on) => send("login", { on })))),
    card("Updates",
      row(`Version ${state.version}`, update.text, update.newer
        ? h("button.push.push-primary", { disabled: update.busy, onclick: () => { update = { ...update, busy: true, text: "Updating…" }; send("update", { what: "install" }); render(); } }, `Update to ${update.newer}`)
        : h("button.push", { disabled: update.busy, onclick: () => { update = { busy: true, text: "Checking…" }; send("update", { what: "check" }); render(); } }, "Check for Updates")),
      row("Update automatically", "New versions are fetched from GitHub and put in place while you are away.", toggle("Update automatically", state.config.auto_update, (auto_update) => set({ auto_update })))),
    card("",
      row("Settings file", "Everything here, and your pinned apps, in plain text.", h("button.push", { onclick: () => send("open", { what: "file" }) }, "Open")),
      row("Restore defaults", "Your pinned apps stay.", armed
        ? h("button.push.push-danger", { onclick: () => { armed = 0; send("reset"); } }, "Restore")
        : h("button.push", { onclick: () => { armed = setTimeout(() => { armed = 0; render(); }, 4000); render(); } }, "Restore…"))),
    card("", row("Something wrong?", "Writes down which icons there are, what they open and what happened lately. It lists your apps and window titles, so look it over before you send it to anyone.",
      h("button.push", { onclick: () => send("open", { what: "report" }) }, "Show Report"))),
    card("", row("Dock on GitHub", "The look of this window and the icon tiles are adapted from Muelle by Crafter Station.", h("button.push", { onclick: () => send("open", { what: "project" }) }, "Open"))),
  ],
};

const zoomed = (c) => slider("Magnified size", c.zoomed, Math.round(c.size), 160, "px", (z) => set({ zoomed: z }, true));

function editor(c) {
  const it = state.icons.find((i) => i.key === chosen);
  if (!it) return null;
  const now = { name: "", picture: "", tile: "", ...c.icon[it.key] };
  const file = h("input", { type: "file", accept: "image/*,.ico", hidden: true, onchange: () => file.files[0] && usePicture(it.key, file.files[0]) });
  const name = h("input.text", { type: "text", maxlength: 60, spellcheck: "false", placeholder: it.name, value: now.name, "aria-label": "Name",
    onchange: () => { setIcon(it.key, { name: name.value.trim() }); render(); },
    onkeydown: (e) => e.key === "Enter" && name.blur() });
  return h("div.editor", {},
    h("div.editor-pic", {}, picOf(it.key), h("button.push", { disabled: !changed(it.key), onclick: () => { delete c.icon[it.key]; send("icon-reset", { key: it.key }); render(); } }, "Reset")),
    h("div", {},
      row("Picture", problem ? null : "PNG, SVG, ICO, JPG or WebP. Square ones with a clear background look best.", file,
        now.picture && h("button.push", { onclick: () => { setIcon(it.key, { picture: "" }); render(); } }, "Remove"),
        h("button.push", { onclick: () => file.click() }, "Choose…")),
      problem && h("div.row.problem", { role: "alert" }, problem),
      row("Tile", null, swatches(now.tile, { "": "Automatic", none: "None" }, (tile) => { setIcon(it.key, { tile }); render(); })),
      row("Name", null, name)));
}

function render() {
  if (!state.config) return;
  document.documentElement.style.setProperty("--accent", state.accent);
  const nav = $("nav"), body = $(".content-body"), top = body.scrollTop, same = body.dataset.page === page;
  const focus = document.activeElement?.closest("nav") ? page : null;
  nav.replaceChildren(...Object.entries(PAGES).map(([id, [name, color, art]]) =>
    h("button.nav-item", { "aria-current": id === page && "page", onclick: () => { page = id; render(); },
      innerHTML: `<svg width="22" height="22" viewBox="0 0 24 24" fill="#fff" aria-hidden="true"><linearGradient id="g-${id}" x2="0" y2="1"><stop stop-color="${color[0]}"/><stop offset="1" stop-color="${color[1]}"/></linearGradient><rect width="24" height="24" fill="url(#g-${id})"/>${art}</svg>${name}` })));
  if (focus) $("[aria-current]", nav).focus();
  $(".content-title").textContent = PAGES[page][0];
  body.replaceChildren(...views[page](state.config));
  body.dataset.page = page;
  body.scrollTop = same ? top : 0;
}

// ---- Talking to the dock --------------------------------------------------------------

host.addEventListener("message", ({ data: m }) => {
  if (m.type === "state") {
    // What is being dragged right now is newer than what was just saved.
    Object.assign(state, { config: { ...m.config, ...waiting }, accent: m.accent, login: m.login, fahrenheit: m.fahrenheit, version: m.version, on_bar: m.on_bar ?? [] });
    $("#version").textContent = m.version;
    document.documentElement.classList.toggle("solid", m.solid);
    if (!document.activeElement?.matches("input:active, .text")) render();
  } else if (m.type === "icons") {
    state.icons = m.list;
    render();
  } else if (m.type === "images") {
    const first = !state.images.has("explorer:true");
    for (const i of m.list) state.images.set(i.key, decode(i));
    if (first) return render();
    for (const old of document.querySelectorAll(".pic[data-key]")) old.replaceWith(picOf(old.dataset.key));
  } else if (m.type === "cities") {
    cities = m.problem ?? (m.list === null ? "The search isn't answering. Are you online?" : m.list.length ? m.list : "No place by that name.");
    render();
  } else if (m.type === "update") {
    update = { newer: m.newer, text: m.failed ? "That didn't work. Are you online?" : m.newer ? "A new version is out." : "This is the latest." };
    if (page === "general") render();
  } else if (m.type === "problem") {
    problem = m.text;
    render();
  } else if (m.type === "show") {
    if (m.key.startsWith("page:")) page = m.key.slice(5);
    else [page, chosen] = ["icons", m.key];
    render();
    $(".editor")?.scrollIntoView({ block: "center" });
  }
});

document.addEventListener("click", (e) => { const b = e.target.closest("[data-window]"); if (b) send("window", { what: b.dataset.window }); });
document.addEventListener("mousedown", (e) => {
  if (e.button) return;
  const edge = e.target.dataset?.edge;
  if (edge) send("window", { what: "resize", edge });
  else if (e.target.closest("[data-drag]") && !e.target.closest("button")) send("window", { what: e.detail === 2 ? "zoom" : "drag" });
});
// A picture dropped beside an icon must not replace the page.
for (const type of ["dragover", "drop"]) document.addEventListener(type, (e) => e.preventDefault());
document.addEventListener("keydown", (e) => { if (e.key === "Escape" && !e.target.matches("input")) send("window", { what: "close" }); });
send("ready", { scale: devicePixelRatio });
