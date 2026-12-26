import { existsSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:https";
import { join, normalize } from "node:path";
import { API_PREFIX, MANIFEST_PREFIX, createHandler } from "../routes.mjs";
import { isMain, parseArgs, run } from "./cli.mjs";
import { parsePublicKeys } from "./verify-manifest.mjs";

const RELEASES = "/pulkitxm/orbweave/releases/download/";

function readFault(dir) {
  const path = join(dir, "fault.json");
  return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {};
}

function resumeFrom(request, size) {
  const match = /^bytes=(\d+)-$/.exec(request.headers.range ?? "");
  const start = match ? Number(match[1]) : 0;
  return start < size ? start : 0;
}

export function damage(bytes, fault) {
  if (fault.corrupt === undefined) {
    return bytes;
  }
  const changed = Buffer.from(bytes);
  changed[fault.corrupt] ^= 0xff;
  return changed;
}

function sendAsset(request, response, path, fault) {
  if (fault.redirect) {
    response.writeHead(302, { Location: fault.redirect }).end();
    return;
  }
  if (fault.status || !existsSync(path) || !statSync(path).isFile()) {
    response.writeHead(fault.status ?? 404).end();
    return;
  }
  const bytes = damage(readFileSync(path), fault);
  const size = fault.size ?? bytes.length;
  const start = resumeFrom(request, bytes.length);
  const headers = { "Content-Length": size - start };
  if (start > 0) {
    headers["Content-Range"] = `bytes ${start}-${size - 1}/${size}`;
  }
  response.writeHead(start > 0 ? 206 : 200, headers);
  const body = bytes.subarray(start, size);
  if (fault.cut === undefined) {
    response.end(body);
    return;
  }
  response.write(body.subarray(0, fault.cut), () => response.destroy());
}

async function sendApi(handler, request, response, url) {
  const answer = await handler.fetch(new Request(url, { method: request.method, headers: request.headers }), {});
  response.writeHead(answer.status, Object.fromEntries(answer.headers));
  response.end(Buffer.from(await answer.arrayBuffer()));
}

export function service({ dir, keys }) {
  const fetcher = async (source) => {
    const path = join(dir, "manifest", source.slice(source.lastIndexOf("/") + 1));
    return existsSync(path) ? new Response(readFileSync(path)) : new Response(null, { status: 404 });
  };
  const handler = createHandler({ keys, fetcher });
  return async (request, response) => {
    const url = new URL(request.url, "https://localhost");
    const fault = readFault(dir);
    if (fault.raw && url.pathname.startsWith(MANIFEST_PREFIX)) {
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(readFileSync(join(dir, fault.raw)));
    } else if (url.pathname.startsWith(API_PREFIX)) {
      await sendApi(handler, request, response, url);
    } else if (url.pathname.startsWith(RELEASES)) {
      sendAsset(request, response, join(dir, "download", normalize(`/${decodeURIComponent(url.pathname.slice(RELEASES.length))}`)), fault);
    } else {
      response.writeHead(404).end();
    }
  };
}

export function main(argv) {
  const options = parseArgs(argv, { repeated: ["public-key"] });
  if (!options.dir || !options.cert || !options["cert-key"] || options["public-key"].length === 0) {
    throw new Error("usage: local-service.mjs --dir <dir> --cert <pem> --cert-key <pem> --public-key <id>=<hex> [--port <port>]");
  }
  const tls = { cert: readFileSync(options.cert), key: readFileSync(options["cert-key"]) };
  const keys = parsePublicKeys(options["public-key"]);
  createServer(tls, service({ dir: options.dir, keys })).listen(Number(options.port ?? 8443), "127.0.0.1");
}

if (isMain(import.meta)) {
  run(main);
}
