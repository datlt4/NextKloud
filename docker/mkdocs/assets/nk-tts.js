// Nút nghe từng đoạn: dùng API TTS của NextKloud cùng origin (token đăng nhập trong localStorage).
(function () {
  var tokV = "";
  var tok = function () { return tokV; };
  var engine = null;
  var cur = null; // {btn, audio}
  function hdr() { return { Authorization: "Bearer " + tok(), "Content-Type": "application/json" }; }
  async function getEngine() {
    if (engine) return engine;
    try {
      var r = await fetch("/api/tts/engine", { headers: hdr() });
      engine = (await r.json()).engine || "auto";
    } catch (e) { engine = "auto"; }
    return engine;
  }
  function textOf(el) {
    var c = el.cloneNode(true);
    c.querySelectorAll(".nk-tts,.katex,.katex-display,pre,.headerlink,script,style").forEach(function (n) { n.remove(); });
    return (c.textContent || "").replace(/\s+/g, " ").trim();
  }
  function stop() {
    if (!cur) return;
    cur.audio && cur.audio.pause();
    cur.btn.classList.remove("on");
    cur = null;
  }
  async function play(btn, el, all) {
    var same = cur && cur.btn === btn;
    stop();
    if (same) return;
    var text = textOf(el);
    if (!text) return;
    var me = (cur = { btn: btn, audio: null });
    btn.classList.add("on");
    try {
      var r = await fetch("/api/tts/synthesize", { method: "POST", headers: hdr(), body: JSON.stringify({ text: text, provider: await getEngine() }) });
      if (!r.ok) throw new Error(r.status);
      var url = URL.createObjectURL(await r.blob());
      if (cur !== me) return;
      var a = (me.audio = new Audio(url));
      a.onended = function () {
        stop();
        var next = all[all.indexOf(btn) + 1];
        if (next) next.click();
      };
      a.onerror = stop;
      await a.play();
    } catch (e) { if (cur === me) stop(); }
  }
  // token đăng nhập do trang NextKloud chứa iframe gửi sang (site có thể khác origin với app, vd app desktop)
  window.addEventListener("message", function (e) {
    if (e.source !== window.parent || !e.data || e.data.nk !== "tok" || !e.data.token || tokV) return;
    tokV = e.data.token;
    init();
  });
  document.addEventListener("DOMContentLoaded", function () {
    if (window.parent !== window) window.parent.postMessage({ nk: "tok?" }, "*");
  });
  function init() {
    var root = document.querySelector(".md-content__inner");
    if (!root) return;
    var els = root.querySelectorAll("p,h1,h2,h3,h4,h5,h6,li:not(:has(p))");
    var btns = [];
    els.forEach(function (el) {
      if (el.closest("pre,.highlight,.arithmatex,table,.md-nav") || !textOf(el)) return;
      var b = document.createElement("button");
      b.className = "nk-tts";
      b.type = "button";
      b.title = "Nghe";
      b.textContent = "🔊";
      btns.push(b);
      b.addEventListener("click", function (e) { e.preventDefault(); play(b, el, btns); });
      el.insertBefore(b, el.firstChild);
    });
  }
})();
