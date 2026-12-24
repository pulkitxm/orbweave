import { spawn } from "node:child_process";
import { ensureBinary } from "./binary.js";

export async function run(args) {
  let binary;
  try {
    binary = await ensureBinary({ log: (line) => process.stderr.write(`${line}\n`) });
  } catch (e) {
    process.stderr.write(`orbweave: ${e.message}\n`);
    process.stderr.write("orbweave: other ways to install: https://orbweave.pulkit.page/docs/install/\n");
    process.exit(1);
  }
  const child = spawn(binary, args, { stdio: "inherit", windowsHide: false });
  process.on("SIGINT", () => {});
  for (const signal of ["SIGTERM", "SIGHUP"]) {
    process.on(signal, () => {
      if (child.exitCode === null) {
        child.kill(signal);
      }
    });
  }
  child.on("error", (e) => {
    process.stderr.write(`orbweave: could not start ${binary}: ${e.message}\n`);
    process.exit(1);
  });
  child.on("exit", (code, signal) => {
    if (signal) {
      process.kill(process.pid, signal);
      return;
    }
    process.exit(code ?? 1);
  });
}
