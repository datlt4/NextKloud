// Nghe từng đoạn như md Obsidian của NextKloud: play/pause, thanh tua, tốc độ. Dùng API TTS cùng server (cache mp3 chung).
(function () {
  var tokV = "";
  var defRate = 1;
  var engine = null;
  var cur = null; // {btn, audio, bar}
  var RATES = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
  var IC = {
    spk: '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H3v6h3l5 4zM15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13"/></svg>',
    play: '<svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><path d="M7 4.5v15l12-7.5z"/></svg>',
    pause: '<svg viewBox="0 0 24 24" width="14" height="14" fill="currentColor"><path d="M6 4.5h4v15H6zM14 4.5h4v15h-4z"/></svg>',
  };
  function hdr() { return { Authorization: "Bearer " + tokV, "Content-Type": "application/json" }; }
  function rate() { var r = parseFloat(localStorage.getItem("nk-rate") || ""); return r > 0 ? r : defRate; }
  function fmt(s) { s = s || 0; return Math.floor(s / 60) + ":" + String(Math.floor(s % 60)).padStart(2, "0"); }
  async function getEngine() {
    if (engine) return engine;
    try {
      var r = await fetch("/api/tts/engine", { headers: hdr() });
      engine = (await r.json()).engine || "auto";
    } catch (e) { engine = "auto"; }
    return engine;
  }
  // text -> Promise<blob URL>: dùng chung cho nghe, đọc trước 3 đoạn kế và "Tải trước"
  var cache = {};
  function audioUrl(text) {
    if (!cache[text]) {
      cache[text] = (async function () {
        var r = await fetch("/api/tts/synthesize", { method: "POST", headers: hdr(), body: JSON.stringify({ text: text, provider: await getEngine() }) });
        if (!r.ok) throw new Error(r.status);
        return URL.createObjectURL(await r.blob());
      })().catch(function (e) { delete cache[text]; throw e; });
    }
    return cache[text];
  }
  function textOf(el) {
    var c = el.cloneNode(true);
    c.querySelectorAll(".nk-tts,.nk-bar,.arithmatex,.katex,.katex-display,pre,.headerlink,script,style").forEach(function (n) { n.remove(); });
    return (c.textContent || "").replace(/\s+/g, " ").trim();
  }
  function stop() {
    if (!cur) return;
    if (cur.audio) cur.audio.pause();
    if (cur.bar) cur.bar.remove();
    cur.btn.classList.remove("busy");
    cur.btn.style.display = "";
    cur = null;
  }
  function mkBar(me, el) {
    var bar = document.createElement("div");
    bar.className = "nk-bar";
    var pp = document.createElement("button");
    pp.type = "button";
    pp.className = "nk-pp";
    pp.innerHTML = IC.pause;
    var t0 = document.createElement("span");
    t0.className = "nk-t";
    t0.textContent = "0:00";
    var sk = document.createElement("input");
    sk.type = "range";
    sk.className = "nk-seek";
    sk.min = 0; sk.max = 0; sk.step = 0.1; sk.value = 0;
    var t1 = document.createElement("span");
    t1.className = "nk-t";
    t1.textContent = "0:00";
    var sel = document.createElement("select");
    sel.className = "nk-rate";
    sel.title = "Tốc độ";
    var cr = rate();
    RATES.concat(RATES.indexOf(cr) < 0 ? [cr] : []).sort(function (a, b) { return a - b; }).forEach(function (r) {
      var o = document.createElement("option");
      o.value = r; o.textContent = r + "×"; o.selected = r === cr;
      sel.appendChild(o);
    });
    bar.append(pp, t0, sk, t1, sel);
    pp.onclick = function () {
      var a = me.audio;
      if (!a) return;
      if (a.paused) { a.play(); pp.innerHTML = IC.pause; } else { a.pause(); pp.innerHTML = IC.play; }
    };
    sk.oninput = function () { if (me.audio) me.audio.currentTime = +sk.value; };
    sel.onchange = function () { localStorage.setItem("nk-rate", sel.value); if (me.audio) me.audio.playbackRate = +sel.value; };
    me.ui = {
      busy: function (on) { sk.disabled = pp.disabled = on; if (on) { t0.textContent = "Đang tạo…"; t0.classList.add("nk-gen"); } else t0.classList.remove("nk-gen"); },
      meta: function (d) { sk.max = d; t1.textContent = fmt(d); },
      time: function (p, d) { sk.value = p; t0.textContent = fmt(p); sk.style.setProperty("--p", (d ? Math.min(100, (p / d) * 100) : 0) + "%"); },
    };
    if (el.tagName === "LI") el.insertAdjacentElement("afterbegin", bar); else el.insertAdjacentElement("beforebegin", bar);
    return bar;
  }
  var chain = false; // chỉ tự sang đoạn kế khi bấm 'Đọc cả bài'
  async function play(btn, el, all) {
    stop();
    var text = textOf(el);
    if (!text) return;
    var me = (cur = { btn: btn, audio: null, bar: null });
    me.bar = mkBar(me, el);
    me.ui.busy(true);
    btn.style.display = "none";
    try {
      var url = await audioUrl(text);
      if (cur !== me) return;
      var a = (me.audio = new Audio(url));
      a.playbackRate = rate();
      me.ui.busy(false);
      a.onloadedmetadata = function () { me.ui.meta(a.duration || 0); };
      a.ontimeupdate = function () { me.ui.time(a.currentTime || 0, a.duration || 0); };
      a.onended = function () {
        stop();
        var next = all[all.indexOf(btn) + 1];
        if (chain && next) next.click();
      };
      a.onerror = stop;
      // đọc trước 3 đoạn kế để chuyển đoạn không phải chờ
      for (var k = 1; k <= 3; k++) {
        var nb = all[all.indexOf(btn) + k];
        if (nb && nb._el) audioUrl(textOf(nb._el)).catch(function () {});
      }
      await a.play();
    } catch (e) { if (cur === me) stop(); }
  }
  // token đăng nhập + tốc độ mặc định do trang NextKloud chứa iframe gửi sang (site có thể khác origin với app, vd app desktop)
  window.addEventListener("message", function (e) {
    if (e.source !== window.parent || !e.data || e.data.nk !== "tok" || !e.data.token || tokV) return;
    tokV = e.data.token;
    if (e.data.rate > 0) defRate = e.data.rate;
    init();
  });
  document.addEventListener("DOMContentLoaded", function () {
    if (window.parent !== window) window.parent.postMessage({ nk: "tok?" }, "*");
  });
  function init() {
    var root = document.querySelector(".md-content__inner");
    if (!root) return;
    var btns = [];
    root.querySelectorAll("p,h1,h2,h3,h4,h5,h6,li:not(:has(p))").forEach(function (el) {
      if (el.closest("pre,.highlight,.arithmatex,table,.md-nav,.nk-bar") || !textOf(el)) return;
      var b = document.createElement("button");
      b.className = "nk-tts";
      b.type = "button";
      b.title = "Nghe";
      b.innerHTML = IC.spk;
      b._el = el;
      btns.push(b);
      b.addEventListener("click", function (e) { e.preventDefault(); if (e.isTrusted) chain = false; play(b, el, btns); });
      el.insertBefore(b, el.firstChild);
    });
    if (btns.length) topBar(root, btns);
  }
  function topBar(root, btns) {
    var bar = document.createElement("div");
    bar.className = "nk-top";
    var all = document.createElement("button");
    all.type = "button";
    all.innerHTML = IC.spk + " <span>Đọc cả bài</span>";
    var pre = document.createElement("button");
    pre.type = "button";
    pre.textContent = "Tải trước";
    pre.title = "Tạo sẵn giọng đọc cho cả bài";
    var st = document.createElement("span");
    st.className = "nk-st";
    bar.append(all, pre, st);
    root.insertAdjacentElement("afterbegin", bar);
    all.onclick = function () {
      if (cur) return stop();
      chain = true;
      btns[0].click();
    };
    var running = false;
    var done = false;
    pre.onclick = async function () {
      if (running) { running = false; return; }
      running = true;
      pre.textContent = "Dừng tải";
      var todo = btns.map(function (b) { return textOf(b._el); }).filter(Boolean);
      var n = 0, failed = 0, i = 0;
      st.textContent = "Đang tải trước 0/" + todo.length;
      async function worker() {
        while (running && i < todo.length) {
          var t = todo[i++];
          try { await audioUrl(t); } catch (e) { failed++; }
          n++;
          st.textContent = "Đang tải trước " + n + "/" + todo.length;
        }
      }
      await Promise.all([worker(), worker(), worker(), worker()]);
      pre.textContent = "Tải trước";
      st.textContent = running ? (failed ? "Đã tải trước (lỗi " + failed + " đoạn)" : "Đã tải trước " + todo.length + " đoạn") : "Đã dừng " + n + "/" + todo.length;
      running = false;
    };
  }
})();
