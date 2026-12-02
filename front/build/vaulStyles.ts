import type { Plugin } from "vite";

const STYLE_ID = "virtual:cyder-vaul.css";
const RESOLVED_STYLE_ID = `\0${STYLE_ID}`;

/** Keep vaul-vue's fixed stylesheet outside JS so style-src-elem stays 'self'. */
export function externalVaulStyles(): Plugin {
  let stylesheet: string | undefined;
  return {
    name: "cyder-external-vaul-styles",
    apply: "build",
    enforce: "pre",
    transform(source, id) {
      if (!id.replaceAll("\\", "/").endsWith("/vaul-vue/dist/index.js")) return null;
      const end = source.indexOf("\n");
      const injection = source.slice(0, end);
      const match = injection.match(/document\.createTextNode\('([^'\\]*)'\)/);
      // Fail on dependency changes instead of silently shipping blocked styles.
      if (end < 0 || !injection.startsWith("(function(){") || !injection.includes("vite-plugin-css-injected-by-js") || !match?.[1]) {
        throw new Error("vaul-vue stylesheet injection changed; update CSS extraction before building");
      }
      // Browsers ignore this malformed 0.4.1 rule; remove it before CSS minification.
      stylesheet = match[1].replace("[data-vaul-handle-hitarea]:{width:100%;height:100%}", "");
      return { code: `import "${STYLE_ID}";\n${source.slice(end + 1)}`, map: null };
    },
    resolveId(id) {
      return id === STYLE_ID ? RESOLVED_STYLE_ID : null;
    },
    load(id) {
      if (id !== RESOLVED_STYLE_ID) return null;
      if (stylesheet === undefined) throw new Error("vaul-vue stylesheet was not extracted");
      return stylesheet;
    },
  };
}
