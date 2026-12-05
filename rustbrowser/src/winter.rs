//! Свет от гирлянды на страницах.
//!
//! Гирлянда живёт в хром-WebView и физически не может осветить контентную
//! WebView: это отдельная поверхность. Чтобы свет читался на сайте, в каждую
//! страницу добавляется неинтерактивный canvas с мягкими пятнами света,
//! повторяющими шаг лампочек. Слой удаляется, когда гирлянда выключена или
//! закончился зимний сезон, и не перехватывает мышь.

use crate::storage;

const TEMPLATE: &str = r##"(function () {
  var ID = "__orvyn-winter-light";
  var CFG = __CFG__;
  function remove() {
    var old = document.getElementById(ID);
    if (old) {
      try { if (old.__orvynAnim) old.__orvynAnim.cancel(); } catch (e) {}
      try { if (old.__orvynCleanup) old.__orvynCleanup(); } catch (e) {}
      old.remove();
    }
  }
  try {
    if (!CFG.on || location.protocol === "orvyn:" || location.protocol === "about:") {
      remove();
      return;
    }
    var sig = JSON.stringify(CFG);
    var el = document.getElementById(ID);
    if (el && el.tagName !== "CANVAS") { remove(); el = null; }
    if (el && el.__orvynSig === sig) return;
    if (!el) {
      el = document.createElement("canvas");
      el.id = ID;
      el.setAttribute("aria-hidden", "true");
      document.documentElement.appendChild(el);
      var syncFs = function () {
        el.style.setProperty("display", document.fullscreenElement ? "none" : "block", "important");
      };
      var syncPrint = function (e) {
        var hide = (e && e.type === "beforeprint") || document.fullscreenElement;
        el.style.setProperty("display", hide ? "none" : "block", "important");
      };
      document.addEventListener("fullscreenchange", syncFs, true);
      window.addEventListener("beforeprint", syncPrint, true);
      window.addEventListener("afterprint", syncPrint, true);
      var onResize = function () {
        if (el.__orvynRaf) return;
        el.__orvynRaf = requestAnimationFrame(function () {
          el.__orvynRaf = 0;
          try { redraw(); } catch (e) {}
        });
      };
      window.addEventListener("resize", onResize, true);
      el.__orvynCleanup = function () {
        document.removeEventListener("fullscreenchange", syncFs, true);
        window.removeEventListener("beforeprint", syncPrint, true);
        window.removeEventListener("afterprint", syncPrint, true);
        window.removeEventListener("resize", onResize, true);
        if (el.__orvynRaf) cancelAnimationFrame(el.__orvynRaf);
      };
      syncFs();
    }
    el.__orvynSig = sig;
    var s = el.style;
    function set(k, v) { s.setProperty(k, v, "important"); }
    function redraw() {
      var dpr = window.devicePixelRatio || 1;
      var w = Math.max(1, window.innerWidth);
      var h = CFG.height;
      el.width = Math.max(1, Math.round(w * dpr));
      el.height = Math.max(1, Math.round(h * dpr));
      s.setProperty("width", w + "px", "important");
      s.setProperty("height", h + "px", "important");
      var ctx = el.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      ctx.globalCompositeOperation = "lighter";
      var rx = CFG.step * 1.35;
      var ry = h * 0.78;
      var count = Math.ceil(w / CFG.step) + 1;
      ctx.save();
      ctx.scale(1, ry / rx);
      for (var i = 0; i < count; i++) {
        for (var k = 0; k < 3; k++) {
          var x = i * CFG.step + CFG.step * (0.25 + 0.25 * k);
          var color = CFG.colors[k % CFG.colors.length];
          var g = ctx.createRadialGradient(x, 0, 0, x, 0, rx);
          g.addColorStop(0, color);
          g.addColorStop(0.32, color);
          g.addColorStop(1, "rgba(0,0,0,0)");
          ctx.fillStyle = g;
          ctx.beginPath();
          ctx.arc(x, 0, rx, 0, Math.PI * 2);
          ctx.fill();
        }
      }
      ctx.restore();
    }
    set("position", "fixed");
    set("top", "0");
    set("left", "0");
    set("right", "0");
    set("margin", "0");
    set("padding", "0");
    set("border", "0");
    set("pointer-events", "none");
    set("user-select", "none");
    set("-webkit-user-select", "none");
    set("z-index", "2147483647");
    set("opacity", String(CFG.opacity));
    set("background", "transparent");
    set("mix-blend-mode", CFG.blend);
    redraw();
    if (el.__orvynAnim) { try { el.__orvynAnim.cancel(); } catch (e) {} el.__orvynAnim = null; }
    var reduce = false;
    try { reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches; } catch (e) {}
    if (CFG.duration > 0 && !reduce) {
      var lo = CFG.anim === "blink" ? 0.45 : 0.72;
      var base = CFG.opacity;
      el.__orvynAnim = el.animate(
        [{ opacity: base * lo }, { opacity: base }, { opacity: base * lo }],
        { duration: CFG.duration, iterations: Infinity, easing: "ease-in-out" }
      );
    }
  } catch (e) {
    remove();
  }
})();
"##;

/// Сгенерировать скрипт слоя света для текущих настроек. Скрипт идемпотентен:
/// его можно выполнять на каждой странице и повторно при смене настроек.
pub fn light_js(settings: &storage::Settings) -> String {
    let on = storage::winter_active(settings) && settings.garland_mode != "off";
    let mode = match settings.garland_mode.as_str() {
        "cold" => "cold",
        "multi" => "multi",
        _ => "warm",
    };
    let step = settings.garland_step.clamp(24, 72) as f64;
    let size = settings.garland_size.clamp(60, 160) as f64 / 100.0;
    let bright = settings.garland_bright.clamp(20, 100) as f64 / 100.0;
    let height = (110.0 + 55.0 * size).round();
    let (c1, c2, c3) = match mode {
        "cold" => (
            "rgba(150,215,255,.42)",
            "rgba(215,242,255,.34)",
            "rgba(120,195,255,.36)",
        ),
        "multi" => (
            "rgba(255,95,95,.38)",
            "rgba(255,210,105,.34)",
            "rgba(85,225,155,.34)",
        ),
        _ => (
            "rgba(255,190,100,.42)",
            "rgba(255,220,150,.34)",
            "rgba(255,165,75,.36)",
        ),
    };
    let anim = match settings.garland_anim.as_str() {
        "blink" | "chase" | "fade" | "random" => settings.garland_anim.as_str(),
        _ => "steady",
    };
    let duration = match anim {
        "blink" => 1400,
        "fade" => 7600,
        "random" => 9100,
        "chase" => 5200,
        _ => 0,
    };
    let cfg = serde_json::json!({
        "on": on,
        "step": step,
        "height": height,
        "colors": [c1, c2, c3],
        "anim": anim,
        "duration": duration,
        "opacity": 0.42 + bright * 0.28,
        "blend": "screen",
    });
    TEMPLATE.replace("__CFG__", &cfg.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn winter_settings() -> storage::Settings {
        let mut s = storage::Settings::default();
        s.winter_on = true;
        s.winter_auto = false;
        s.garland_mode = "warm".to_string();
        s
    }

    #[test]
    fn light_is_enabled_only_with_garland() {
        let mut s = winter_settings();
        let js = light_js(&s);
        assert!(js.contains("\"on\":true"));
        assert!(js.contains("__orvyn-winter-light"));
        assert!(!js.contains("__CFG__"));
        s.garland_mode = "off".to_string();
        assert!(light_js(&s).contains("\"on\":false"));
    }

    #[test]
    fn light_uses_mode_colors_and_step() {
        let mut s = winter_settings();
        s.garland_mode = "cold".to_string();
        s.garland_step = 72;
        let js = light_js(&s);
        assert!(js.contains("rgba(150,215,255,.42)"));
        assert!(js.contains("\"step\":72.0"));
        s.garland_mode = "multi".to_string();
        assert!(light_js(&s).contains("rgba(255,95,95,.38)"));
    }
}
