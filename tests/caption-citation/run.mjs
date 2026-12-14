import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, preview } from "vite";

function runEgo(script) {
  return new Promise((resolve, reject) => {
    const child = spawn("ego-browser", ["nodejs"], { stdio: ["pipe", "pipe", "pipe"] });
    const outputs = ["", ""];
    [child.stdout, child.stderr].forEach((stream, index) => {
      stream.setEncoding("utf8");
      stream.on("data", chunk => { outputs[index] += chunk; });
    });
    child.on("error", reject);
    child.stdin.on("error", reject);
    child.on("close", (code, signal) => {
      const output = outputs.join("\n");
      if (code === 0) resolve(output);
      else reject(new Error(`Ego Browser exited with ${code ?? signal}.\n${output}`));
    });
    child.stdin.end(script);
  });
}

const fixtureDir = await mkdtemp(join(tmpdir(), "malimana-caption-citation-"));
let server;
try {
  const config = {
    root: fileURLToPath(new URL("../..", import.meta.url)),
    configFile: false,
    cacheDir: join(fixtureDir, "cache"),
    logLevel: "error",
    build: {
      outDir: join(fixtureDir, "dist"),
      rollupOptions: { input: fileURLToPath(new URL("./fixture.html", import.meta.url)) },
    },
  };
  await build(config);
  server = await preview({
    ...config,
    preview: { host: "127.0.0.1", port: 0, strictPort: true },
  });
  const address = server.httpServer.address();
  if (!address || typeof address === "string") throw new Error("The fixture server did not bind to a port.");

  const fixtureUrl = `http://127.0.0.1:${address.port}/tests/caption-citation/fixture.html`;
  const taskName = `malimana caption citation test ${randomUUID()}`;
  const verify = (await readFile(new URL("./filters.mjs",import.meta.url),"utf8")) + "\n" + (await readFile(new URL("./meeting-result.mjs", import.meta.url), "utf8")) + "\n" +
    (await readFile(new URL("./accuracy.mjs", import.meta.url), "utf8")) + "\n" +
    await readFile(new URL("./korean.mjs", import.meta.url), "utf8");
  const checkName = process.argv.includes("--filters") ? "verifyFilters" : process.argv.includes("--korean") ? "verifyKorean"
    : process.argv.includes("--accuracy") ? "verifyAccuracy"
    : process.argv.includes("--result") ? "verifyMeetingResult" : null;
  const workflow = checkName ? `
    const task = await taskSpace(taskName);
    const check = await ${checkName}(task.page("p1"),fixtureUrl);
    console.log("MALIMANA_CAPTION_CITATION " + JSON.stringify({...check,spaceId:task.spaceId}));
  ` : await readFile(new URL("./workflow.mjs", import.meta.url), "utf8");
  const output = await runEgo(
    `const fixtureUrl = ${JSON.stringify(fixtureUrl)};\nconst taskName = ${JSON.stringify(taskName)};\n${verify}\n${workflow}`,
  );
  const marker = "MALIMANA_CAPTION_CITATION ";
  const reportLine = output.split("\n").find(line => line.startsWith(marker));
  if (!reportLine) throw new Error(`The caption citation test did not return a result.\n${output}`);
  const report = JSON.parse(reportLine.slice(marker.length));
  if (!Number.isSafeInteger(report.spaceId)) throw new Error("The test did not identify its browser space.");

  await runEgo(`
const space = (await listTaskSpaces()).find(entry => entry.id === ${report.spaceId});
if (space?.ownership === "agent") {
  const task = await taskSpace(space.id);
  await task.finish({ keep: [] });
}
`);
  if (!report.passed) throw new Error(report.message);
  console.log(report.message);
} catch (failure) {
  console.error(failure instanceof Error ? failure.message : String(failure));
  process.exitCode = 1;
} finally {
  try {
    await server?.close();
  } finally {
    await rm(fixtureDir, { recursive: true, force: true });
  }
}
