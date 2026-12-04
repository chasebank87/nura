import DOMPurify from "dompurify";
import { Marked } from "marked";

const escape = (text: string) => text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

// Raw HTML shows as text. Links and images show their words, so nothing is opened or loaded.
const marked = new Marked({
  async: false,
  renderer: {
    html: ({ text }) => escape(text),
    image: ({ text }) => escape(text || "Image"),
    link({ tokens }) { return `<u>${this.parser.parseInline(tokens)}</u>`; },
    checkbox: ({ checked }) => (checked ? "[x] " : "[ ] "),
  },
});

const tags = ["h1", "h2", "h3", "h4", "h5", "h6", "p", "br", "hr", "ul", "ol", "li", "blockquote", "pre", "code", "em", "strong", "del", "u", "table", "thead", "tbody", "tr", "th", "td"];

/** Markdown to HTML with no attributes at all. */
export function markdown(source: string): string {
  return DOMPurify.sanitize(marked.parse(source) as string, { ALLOWED_TAGS: tags, ALLOWED_ATTR: [], ALLOW_DATA_ATTR: false, ALLOW_ARIA_ATTR: false });
}

/** Adds line breaks to JSON without touching its values, so long numbers stay exact. Null when it isn't JSON. */
export function json(source: string): string | null {
  try {
    JSON.parse(source);
  } catch {
    return null;
  }
  let depth = 0;
  const line = () => `\n${"  ".repeat(Math.min(depth, 50))}`;
  const parts = source.match(/"(?:[^"\\]|\\.)*"|[{}[\],:]|[^\s{}[\],:"]+/g) ?? [];
  return parts
    .map((part, i) => {
      if (part === "{" || part === "[") {
        depth++;
        return "}]".includes(parts[i + 1]) ? part : part + line();
      }
      if (part === "}" || part === "]") {
        depth--;
        return "{[".includes(parts[i - 1]) ? part : line() + part;
      }
      if (part === ",") return part + line();
      return part === ":" ? ": " : part;
    })
    .join("");
}
