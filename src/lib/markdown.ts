// Rendu Markdown sécurisé + coloration syntaxique + bouton « Copier ».
import { marked } from "marked";
import DOMPurify from "dompurify";
import hljs from "highlight.js/lib/common";

marked.setOptions({ gfm: true, breaks: true });

export function renderMarkdown(source: string, host: HTMLElement): void {
  const html = DOMPurify.sanitize(marked.parse(source, { async: false }) as string);
  host.innerHTML = html;
  host.querySelectorAll<HTMLPreElement>("pre").forEach(enhanceBlock);
}

function enhanceBlock(pre: HTMLPreElement): void {
  if (pre.parentElement?.classList.contains("code-block")) return;

  const code = pre.querySelector("code");
  if (code) hljs.highlightElement(code);
  const lang = code?.className.match(/language-(\S+)/)?.[1] ?? "texte";

  const wrap = document.createElement("div");
  wrap.className = "code-block";

  const bar = document.createElement("div");
  bar.className = "code-bar";
  const label = document.createElement("span");
  label.textContent = lang;
  const button = document.createElement("button");
  button.type = "button";
  button.className = "copy";
  button.textContent = "Copier";
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(code?.textContent ?? pre.textContent ?? "");
      button.textContent = "Copié";
    } catch {
      button.textContent = "Échec";
    }
    window.setTimeout(() => (button.textContent = "Copier"), 1500);
  });
  bar.append(label, button);

  pre.replaceWith(wrap);
  wrap.append(bar, pre);
}
