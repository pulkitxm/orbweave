import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export function isMain(meta) {
  return process.argv[1] !== undefined && meta.url === pathToFileURL(process.argv[1]).href;
}

export function parseArgs(argv, { flags = [], repeated = [] } = {}) {
  const options = { _: [] };
  for (const name of repeated) {
    options[name] = [];
  }
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (!arg.startsWith("--")) {
      options._.push(arg);
      continue;
    }
    const name = arg.slice(2);
    if (flags.includes(name)) {
      options[name] = true;
      continue;
    }
    const value = argv[++i];
    if (value === undefined) {
      throw new Error(`--${name} needs a value`);
    }
    if (repeated.includes(name)) {
      options[name].push(value);
    } else {
      options[name] = value;
    }
  }
  return options;
}

export function readSecret(spec) {
  if (spec.startsWith("env:")) {
    const value = process.env[spec.slice(4)];
    if (!value) {
      throw new Error(`environment variable ${spec.slice(4)} is empty`);
    }
    return value;
  }
  return readFileSync(spec, "utf8");
}

export async function run(main) {
  try {
    process.exitCode = (await main(process.argv.slice(2))) ?? 0;
  } catch (e) {
    process.stderr.write(`${e.message}\n`);
    process.exitCode = 1;
  }
}
