// Task 20: parse/compile generated source. This never executes an example,
// imports an SDK client at runtime, opens a listener, or sends a model request.
import { mkdir, mkdtemp, writeFile, readFile, access } from "node:fs/promises";
import { resolve, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";
import { generateConnectionExamples } from "../../front/src/pages/account-model/connectionExamples.ts";
import { connectionCases } from "../../front/tests/fixtures/connectionExamples.ts";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const environment = join(repository, ".tmp/connection-examples");
const compiler = join(environment, "node_modules/.bin/tsc");
await access(compiler); // Missing isolation dependencies is an error, never a skip.
await mkdir(join(environment, "generated"), { recursive: true });
const output = await mkdtemp(join(environment, "generated/syntax-"));
const names = ["provider/org/Model-V1", "models/org/中文🦊", "provider/o'\"rg next\u2028\u2029", "provider/$(touch SHOULD_NOT_RUN)`cmd`\\%2F", "provider/../?&x#"];
const files = { python: [], typescript: [], curl: [] };
let ordinal = 0;
for (const name of names) {
  for (const input of connectionCases(name)) {
    const examples = generateConnectionExamples(input);
    for (const [language, example] of Object.entries(examples)) {
      const suffix = language === "python" ? ".py" : language === "typescript" ? ".mts" : ".sh";
      const path = join(output, `case-${ordinal}${suffix}`);
      await writeFile(path, example.code);
      files[language].push(path);
    }
    ordinal++;
  }
}
function run(program, args) {
  const result = spawnSync(program, args, { cwd: environment, encoding: "utf8", timeout: 120000, maxBuffer: 8 * 1024 * 1024 });
  if (result.error || result.status !== 0) throw new Error(`${program} failed: ${result.error ?? ""}\n${result.stdout}\n${result.stderr}\nArtifacts: ${output}`);
}
run(join(environment, ".venv/bin/python"), ["-c", "import ast,sys,pathlib\nfor name in sys.argv[1:]: ast.parse(pathlib.Path(name).read_text(),filename=name)", ...files.python]);
for (const path of files.curl) run("sh", ["-n", path]);
run(compiler, ["--target", "es2022", "--module", "nodenext", "--moduleResolution", "nodenext", "--strict", "--skipLibCheck", "--types", "node", "--outDir", join(output, "compiled"), ...files.typescript]);
const manifest = JSON.parse(await readFile(join(environment, "package.json"), "utf8"));
const result = { stage: "syntax-and-sdk-types-only", requests_executed: 0, names: names.length, cases: ordinal, examples: Object.fromEntries(Object.entries(files).map(([name, values]) => [name, values.length])), sdk: manifest.devDependencies, artifacts: output };
await writeFile(join(output, "results.json"), JSON.stringify(result, null, 2) + "\n");
console.log(JSON.stringify(result, null, 2));
