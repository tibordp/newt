import { commands } from "../../../lib/bindings";
import { safeSilent } from "../../../lib/ipc";
import styles from "../SettingsEditor.module.scss";

export function TemplateReference() {
  return (
    <details className={styles.templateHelp}>
      <summary>Template reference</summary>
      <div className={styles.templateHelpBody}>
        <p>
          The <b>Command</b> field uses{" "}
          <button
            type="button"
            className={styles.inlineLink}
            onClick={() =>
              safeSilent(commands.openUrl("https://docs.rs/minijinja"))
            }
          >
            Jinja2
          </button>{" "}
          templates. Everything inserted with <code>{"{{ … }}"}</code> is quoted
          for the shell the command runs in, so a file name is always one
          argument; a list becomes one argument per item. Use <code>raw</code>{" "}
          to insert shell syntax as-is.
        </p>

        <h4>Variables</h4>
        <table>
          <tbody>
            <tr>
              <td>
                <code>{"{{ dir }}"}</code>
              </td>
              <td>Current pane directory</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ other_dir }}"}</code>
              </td>
              <td>Other pane directory</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ hostname }}"}</code>
              </td>
              <td>Machine hostname</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ env.HOME }}"}</code>
              </td>
              <td>Environment variable (any name)</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.name }}"}</code>
              </td>
              <td>Focused file name</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.path }}"}</code>
              </td>
              <td>Focused file full path</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.source }}"}</code>
              </td>
              <td>
                Underlying real path for virtual entries (e.g. search hits);
                empty for ordinary files
              </td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.stem }}"}</code>
              </td>
              <td>Filename without extension</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.ext }}"}</code>
              </td>
              <td>File extension</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.size }}"}</code>
              </td>
              <td>File size in bytes</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.modified }}"}</code>
              </td>
              <td>Last modified (Unix timestamp)</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ file.is_dir }}"}</code>
              </td>
              <td>Whether focused item is a directory</td>
            </tr>
            <tr>
              <td>
                <code>{"{{ files }}"}</code>
              </td>
              <td>Selected files (or focused file)</td>
            </tr>
          </tbody>
        </table>

        <h4>Filters</h4>
        <table>
          <tbody>
            <tr>
              <td>
                <code>{"raw"}</code>
              </td>
              <td>Insert as-is, without quoting</td>
            </tr>
            <tr>
              <td>
                <code>{"shell_quote"}</code>
              </td>
              <td>Quote explicitly (already done by default)</td>
            </tr>
            <tr>
              <td>
                <code>{"basename"}</code>
              </td>
              <td>Extract filename from path</td>
            </tr>
            <tr>
              <td>
                <code>{"dirname"}</code>
              </td>
              <td>Extract directory from path</td>
            </tr>
            <tr>
              <td>
                <code>{"stem"}</code>
              </td>
              <td>Filename without extension</td>
            </tr>
            <tr>
              <td>
                <code>{"ext"}</code>
              </td>
              <td>Extract extension from path</td>
            </tr>
            <tr>
              <td>
                <code>{"regex_replace(pattern, replacement)"}</code>
              </td>
              <td>Regex substitution</td>
            </tr>
            <tr>
              <td>
                <code>{"join_path"}</code>
              </td>
              <td>Join path segments</td>
            </tr>
          </tbody>
        </table>

        <h4>Functions</h4>
        <table>
          <tbody>
            <tr>
              <td>
                <code>{'prompt("Label", default="")'}</code>
              </td>
              <td>Show input dialog before running</td>
            </tr>
            <tr>
              <td>
                <code>{'confirm("Are you sure?")'}</code>
              </td>
              <td>Show confirmation — aborts if declined</td>
            </tr>
          </tbody>
        </table>

        <h4>Examples</h4>
        <pre className={styles.userCmdCode}>
          {"tar czf {{ file.stem }}.tar.gz {{ files | map(attribute='name') }}"}
        </pre>
        <pre className={styles.userCmdCode}>
          {'mv -- {{ file.name }} {{ prompt("New name", file.name) }}'}
        </pre>
        <pre className={styles.userCmdCode}>
          {'ls {{ prompt("Flags", "-la") | raw }} {{ dir }}'}
        </pre>
        <pre className={styles.userCmdCode}>
          {
            '{% do confirm("Play " ~ file.name ~ "?" ) %} paplay {{ file.path }}'
          }
        </pre>
      </div>
    </details>
  );
}
