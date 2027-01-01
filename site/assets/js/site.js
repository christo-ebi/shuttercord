// The phone tour, the clips, the enlarged screenshots and the reveal on scroll.
(() => {
  const root = document.documentElement;
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  const theme = () => (root.classList.contains("dark") ? "dark" : "light");

  function tour() {
    const phone = document.getElementById("tour");
    const data = document.getElementById("tour-data");
    if (!phone || !data) return;
    const { images, spots } = JSON.parse(data.textContent);
    const screen = phone.querySelector(".sc-screen");
    const caption = document.querySelector("#tour-caption span:last-child");
    const PHOTOS = 12;
    const names = { home: "Home", gallery: "Gallery", remote: "Remote", settings: "Settings" };
    const captions = {
      home: "Home: what's on the card",
      gallery: "Gallery: tap a photo to open it",
      remote: "Remote: press the shutter",
      settings: "Settings: make it yours",
    };
    const order = ["home", "gallery", "remote", "settings"];
    let at = "home";
    let busy = false;

    const isPhoto = (s) => s.startsWith("photo-");
    const src = (s) => images[theme()][s];
    const load = async (s) => {
      const img = new Image(720, 1616);
      img.src = src(s);
      img.alt = isPhoto(s) ? "A photo, with its details and a save button" : `The app's ${names[s]} screen`;
      img.draggable = false;
      await img.decode().catch(() => {});
      return img;
    };

    // What can be tapped on a screen: [label, where to go or what to do, box].
    function targets(s) {
      const list = [];
      if (isPhoto(s)) {
        const n = Number(s.slice(6));
        if (n > 1) list.push(["Previous photo", `photo-${n - 1}`, [0, 22, 30, 36]]);
        if (n < PHOTOS) list.push(["Next photo", `photo-${n + 1}`, [70, 22, 30, 36]]);
        list.push(["Back to the gallery", "gallery", spots.photo.back]);
        return list;
      }
      for (const [name, box] of Object.entries(spots[s])) {
        if (name === s) continue;
        if (name === "open-gallery") list.push(["Open gallery", "gallery", box]);
        else if (name === "back") list.push(["Back to Home", "home", box]);
        else if (name === "shutter") list.push(["Take a photo", shoot, box]);
        else if (isPhoto(name)) list.push([`Open photo ${name.slice(6)}`, name, box]);
        else list.push([names[name], name, box]);
      }
      return list;
    }

    function buttons(focus) {
      screen.querySelectorAll("button").forEach((b) => b.remove());
      for (const [label, action, [x, y, w, h]] of targets(at)) {
        const b = document.createElement("button");
        b.type = "button";
        b.setAttribute("aria-label", label);
        b.style.cssText = `left:${x}%;top:${y}%;width:${w}%;height:${h}%`;
        // Small round buttons get a finger-sized target.
        if (w < 8) b.style.cssText = `left:${x - 3}%;top:${y - 1.5}%;width:${w + 6}%;height:${h + 3}%`;
        if (label === "Open gallery") b.className = "is-hinted";
        b.addEventListener("click", () => (typeof action === "string" ? go(action, [x + w / 2, y + h / 2]) : action()));
        screen.append(b);
      }
      if (focus) screen.querySelector("button")?.focus({ preventScroll: true });
    }

    function move(from, to, point) {
      if (!isPhoto(from) && isPhoto(to)) return ["open", point];
      if (isPhoto(from) && !isPhoto(to)) {
        const box = spots.gallery[from];
        return ["close", [box[0] + box[2] / 2, box[1] + box[3] / 2]];
      }
      const forward = isPhoto(from) ? Number(to.slice(6)) > Number(from.slice(6)) : order.indexOf(to) > order.indexOf(from);
      return [forward ? "next" : "prev", point];
    }

    async function go(to, point = [50, 50]) {
      if (busy || to === at) return;
      busy = true;
      phone.classList.add("is-used");
      const keyboard = screen.querySelector("button:focus-visible");
      const old = screen.querySelectorAll("img");
      const img = await load(to);
      const [kind, [x, y]] = move(at, to, point);
      at = to;
      screen.style.setProperty("--x", `${x}%`);
      screen.style.setProperty("--y", `${y}%`);
      old.forEach((o) => o.classList.add(`out-${kind}`));
      img.classList.add(`in-${kind}`);
      screen.append(img);
      if (kind === "close") old.forEach((o) => screen.append(o));
      caption.textContent = isPhoto(to) ? "Photo: tap its edges for the next one" : captions[to];
      await Promise.all(
        screen.getAnimations({ subtree: true }).filter((a) => a.animationName?.startsWith("tour-")).map((a) => a.finished.catch(() => {})),
      );
      old.forEach((o) => o.remove());
      img.className = "";
      buttons(keyboard);
      busy = false;
      // The screens next to this one, so they open at once.
      for (const [, next] of targets(at)) if (typeof next === "string" && !isPhoto(next)) new Image().src = src(next);
    }

    function shoot() {
      phone.classList.add("is-used");
      screen.querySelectorAll(".sc-flash, .sc-toast").forEach((e) => e.remove());
      const flash = document.createElement("span");
      flash.className = "sc-flash";
      const toast = document.createElement("span");
      toast.className = "sc-toast";
      toast.textContent = "Photo saved on the card";
      screen.append(flash, toast);
      caption.textContent = "Photo saved on the card";
      setTimeout(() => flash.remove(), 400);
      setTimeout(() => toast.remove(), 2600);
    }

    // Swiping between photos, as in the app.
    let startX = null;
    screen.addEventListener("pointerdown", (e) => (startX = e.clientX));
    screen.addEventListener("pointerup", (e) => {
      const dx = startX === null ? 0 : e.clientX - startX;
      startX = null;
      if (!isPhoto(at) || Math.abs(dx) < 40) return;
      const n = Number(at.slice(6)) + (dx < 0 ? 1 : -1);
      if (n >= 1 && n <= PHOTOS) go(`photo-${n}`);
    });

    new MutationObserver(async () => {
      if (screen.querySelectorAll("img").length !== 1) return;
      const img = screen.querySelector("img");
      if (!img.src.endsWith(src(at))) img.replaceWith(await load(at));
    }).observe(root, { attributes: true, attributeFilter: ["class"] });

    buttons();
  }

  function clips() {
    const seen = new IntersectionObserver(
      (entries) =>
        entries.forEach(({ target: v, isIntersecting }) => {
          if (!isIntersecting) v.pause();
          else if (!still.matches && !v.dataset.stopped) v.play().catch(() => {});
        }),
      { threshold: 0.4 },
    );
    document.querySelectorAll(".sc-clip video").forEach((v) => {
      const b = v.closest(".sc-phone").querySelector(".sc-play");
      const label = () => {
        b.classList.toggle("is-playing", !v.paused);
        b.setAttribute("aria-label", v.paused ? "Play the clip" : "Pause the clip");
      };
      v.addEventListener("play", label);
      v.addEventListener("pause", label);
      b.addEventListener("click", () => {
        if (v.paused) {
          delete v.dataset.stopped;
          v.play();
        } else {
          v.dataset.stopped = "1";
          v.pause();
        }
      });
      seen.observe(v);
    });
  }

  function zoom() {
    const box = document.getElementById("zoom");
    if (!box) return;
    document.querySelectorAll("[data-zoom]").forEach((b) =>
      b.addEventListener("click", () => {
        const img = [...b.querySelectorAll("img")].find((i) => i.offsetParent !== null);
        box.querySelector("img")?.remove();
        box.append(img.cloneNode());
        box.showModal();
      }),
    );
    box.addEventListener("click", (e) => e.target.closest("button") || box.close());
  }

  function reveal() {
    const items = document.querySelectorAll(".reveal");
    const io = new IntersectionObserver(
      (entries) =>
        entries.forEach((e) => {
          if (!e.isIntersecting) return;
          e.target.classList.add("is-in");
          io.unobserve(e.target);
        }),
      { rootMargin: "0px 0px -8% 0px" },
    );
    items.forEach((i) => io.observe(i));
  }

  tour();
  clips();
  zoom();
  reveal();
})();
