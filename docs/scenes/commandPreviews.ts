import type { CommandPreview, CommandPreviews } from "../../src/lib/bindings";

type Item = { name: string; is_dir?: boolean };

const quote = (text: string) =>
  /^[\w./:@%+=,-]+$/.test(text) ? text : `'${text}'`;

/// Stands in for `preview_user_commands`: enough of the template language
/// for the commands the scenes show.
export function commandPreviews(
  runs: string[],
  { dir, otherDir, items }: { dir: string; otherDir: string; items: Item[] },
): CommandPreviews {
  const attribute = (item: Item, name: string): string => {
    const dot = item.is_dir ? -1 : item.name.lastIndexOf(".");
    const values: Record<string, string> = {
      name: item.name,
      path: `${dir}/${item.name}`,
      stem: dot > 0 ? item.name.slice(0, dot) : item.name,
      ext: dot > 0 ? item.name.slice(dot + 1) : "",
    };
    if (name in values) return values[name];
    throw `unknown attribute “${name}”. Available: name, path, source, stem, ext, is_dir, size, modified`;
  };

  const preview = (run: string): CommandPreview => {
    const result: CommandPreview = {
      parts: [],
      truncated: false,
      problem: null,
      prompts: [],
      confirms: [],
    };
    const value = (expression: string): string => {
      const list = expression.match(/^files \| map\(attribute='(\w+)'\)$/);
      if (list) {
        return items.map((item) => quote(attribute(item, list[1]))).join(" ");
      }
      const file = expression.match(/^file\.(\w+)$/);
      if (file) return quote(attribute(items[0], file[1]));
      const prompt = expression.match(/^prompt\('(.*?)'(?:, (.*))?\)$/);
      if (prompt) {
        const answer = prompt[2]?.startsWith("'")
          ? prompt[2].slice(1, -1)
          : prompt[2]
            ? value(prompt[2])
            : "";
        result.prompts.push({ label: prompt[1], default: answer });
        return answer ? quote(answer) : "…";
      }
      if (expression === "dir") return quote(dir);
      if (expression === "other_dir") return quote(otherDir);
      throw `unknown variable “${expression}”. Available: file, files, dir, other_dir, hostname, env`;
    };
    try {
      for (const [, text, expression] of run.matchAll(
        /([^{]+)|\{\{ (.*?) \}\}/g,
      )) {
        result.parts.push(
          text !== undefined
            ? { text, inserted: false }
            : { text: value(expression), inserted: true },
        );
      }
    } catch (message) {
      result.parts = [];
      result.problem = { message: String(message), mistake: true };
    }
    return result;
  };

  return {
    target: {
      count: items.length,
      name: items[0]?.name ?? null,
      is_dir: !!items[0]?.is_dir,
    },
    commands: runs.map(preview),
  };
}
