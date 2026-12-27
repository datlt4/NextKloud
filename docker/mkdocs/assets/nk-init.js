// KaTeX auto-render cho công thức pymdownx.arithmatex (generic): \( \) và \[ \]
document.addEventListener("DOMContentLoaded", function () {
  var root = document.querySelector(".md-content");
  if (root && window.renderMathInElement) {
    window.renderMathInElement(root, {
      delimiters: [
        { left: "\\[", right: "\\]", display: true },
        { left: "\\(", right: "\\)", display: false },
      ],
      throwOnError: false,
    });
  }
});
