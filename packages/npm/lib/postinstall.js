import { ensureBinary } from "./binary.js";

if (!process.env.ORBWEAVE_SKIP_DOWNLOAD) {
  try {
    await ensureBinary();
  } catch (e) {
    process.stderr.write(`orbweave: the binary will be downloaded on first run (${e.message})\n`);
  }
}
