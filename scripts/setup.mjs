// Downloads the pinned llama.cpp and PDFium builds for this computer into ./engine.
// Every file is checked against a known SHA-256 before it is unpacked.
import { createHash } from "node:crypto"
import { execFileSync } from "node:child_process"
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"

const root = join(dirname(fileURLToPath(import.meta.url)), "..")
const LLAMA = "https://github.com/ggml-org/llama.cpp/releases/download/b13682"
const WHISPER = "https://github.com/ggml-org/whisper.cpp/releases/download/b5907"
const WHISPER_SOURCE = "https://github.com/ggml-org/whisper.cpp/archive/5eaee0cc9024eb9e9a99469199920c8b7f5cb9ec.tar.gz"
const PDFIUM = "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8230"

const builds = {
  "win32-x64": {
    llama: ["llama-b13682-bin-win-vulkan-x64.zip", "16bca50d4a50a506355a1cbfda194ace59f7dded149c2efddf9d2d8a414a8621"],
    pdfium: ["pdfium-win-x64.tgz", "87e9e231c61305fb571cd18e2fa19f9d95a2f3604bd2214a82153da9bfaebdfa"],
    voice: ["whisper-bin-x64.zip", "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b"],
    server: "llama-server.exe",
    pdfiumLib: "bin/pdfium.dll",
  },
  "win32-arm64": {
    // Works on the graphics chip of a Snapdragon, and on the processor where there is none
    llama: ["llama-b13682-bin-win-opencl-adreno-arm64.zip", "51a111e8d5e4200f1a5e95c5ae6e547fe9c3ee9b92eec07219f0de976b27f3e1"],
    pdfium: ["pdfium-win-arm64.tgz", "30d2aa5c8f29a75bb3cb4c722c41231b4c81eb0712125f1fc36a19d08e6d5fe9"],
    voiceSource: ["whisper.cpp.tar.gz", "2779bca626cadd18674fdd41ffa73e4fbf2dd90df5977d96fd36c97c1c9b68c9"],
    server: "llama-server.exe",
    pdfiumLib: "bin/pdfium.dll",
  },
  "darwin-arm64": {
    llama: ["llama-b13682-bin-macos-arm64.tar.gz", "6b3f1669527ad0d635c8cf7ab688c1f74915e929e2ffc62e64a5b04319e806ad"],
    pdfium: ["pdfium-mac-arm64.tgz", "ff40366e606f1e8fc60a1bc263794f386ec6ce0c891f714d87f2e7c38e324110"],
    // There is no finished build of the part that hears, so it is built here
    voiceSource: ["whisper.cpp.tar.gz", "2779bca626cadd18674fdd41ffa73e4fbf2dd90df5977d96fd36c97c1c9b68c9"],
    server: "llama-server",
    pdfiumLib: "lib/libpdfium.dylib",
  },
}

const target = `${process.platform}-${process.arch}`
const build = builds[target]
if (!build) {
  console.error(`No engine build for ${target}. Supported: ${Object.keys(builds).join(", ")}`)
  process.exit(1)
}

const engine = join(root, "engine")
const stamp = join(engine, "version.txt")
const version = `5 ${target} ${build.llama[1]} ${build.pdfium[1]} ${(build.voice ?? build.voiceSource)[1]}`
if (existsSync(stamp) && readFileSync(stamp, "utf8") === version) {
  console.log("Engine is already set up")
  process.exit(0)
}

// Windows ships bsdtar, which also opens zip files. A tar from Git Bash does not.
const tar = process.platform === "win32" ? join(process.env.SystemRoot, "System32", "tar.exe") : "tar"

const fetchAndUnpack = (base, [name, sha], into) => unpack(`${base}/${name}`, [name, sha], into)

async function unpack(url, [name, sha], into) {
  console.log(`Downloading ${name}`)
  const res = await fetch(url)
  if (!res.ok) throw new Error(`${name} failed with HTTP ${res.status}`)
  const data = Buffer.from(await res.arrayBuffer())
  const got = createHash("sha256").update(data).digest("hex")
  if (got !== sha) throw new Error(`${name} has the wrong checksum`)
  mkdirSync(into, { recursive: true })
  const archive = join(into, name)
  writeFileSync(archive, data)
  execFileSync(tar, ["-xf", archive, "-C", into])
  rmSync(archive)
}

function findDir(dir, file) {
  const entries = readdirSync(dir, { withFileTypes: true })
  if (entries.some((e) => !e.isDirectory() && e.name === file)) return dir
  for (const e of entries.filter((e) => e.isDirectory())) {
    const hit = findDir(join(dir, e.name), file)
    if (hit) return hit
  }
  return null
}

/** The copies that Visual Studio and its Build Tools include for shipping with apps. */
function runtimeFolder(kind) {
  const vswhere = join(process.env["ProgramFiles(x86)"], "Microsoft Visual Studio", "Installer", "vswhere.exe")
  const args = ["-products", "*", "-latest", "-property", "installationPath"]
  const studio = execFileSync(vswhere, args, { encoding: "utf8" }).trim()
  const redist = join(studio, "VC", "Redist", "MSVC")
  for (const version of readdirSync(redist).sort().reverse()) {
    const ours = join(redist, version, process.arch)
    const crt = existsSync(ours) && readdirSync(ours).find((name) => new RegExp(`^Microsoft\\.VC\\d+\\.${kind}$`).test(name))
    if (crt) return join(ours, crt)
  }
  throw new Error("The Microsoft C++ Build Tools are missing")
}

const temp = join(root, "engine-download")
rmSync(temp, { recursive: true, force: true })
await Promise.all([
  fetchAndUnpack(LLAMA, build.llama, join(temp, "llama")),
  fetchAndUnpack(PDFIUM, build.pdfium, join(temp, "pdfium")),
  build.voice && fetchAndUnpack(WHISPER, build.voice, join(temp, "voice")),
  build.voiceSource && unpack(WHISPER_SOURCE, build.voiceSource, join(temp, "voice")),
])

rmSync(engine, { recursive: true, force: true })
mkdirSync(engine, { recursive: true })
const llamaDir = findDir(join(temp, "llama"), build.server)
if (!llamaDir) throw new Error(`${build.server} is missing from the download`)
renameSync(llamaDir, join(engine, "llama"))
renameSync(join(temp, "pdfium", build.pdfiumLib), join(engine, build.pdfiumLib.split("/").pop()))
renameSync(join(temp, "pdfium", "LICENSE"), join(engine, "PDFIUM-LICENSE"))
renameSync(join(temp, "pdfium", "licenses"), join(engine, "pdfium-licenses"))
if (process.platform === "win32") {
  // The engine needs Microsoft's C++ runtime, which not every PC has
  const runtime = runtimeFolder("CRT")
  const voice = join(engine, "voice")
  mkdirSync(voice)
  // Only what writes down speech, the download has a lot more
  const from = build.voice && findDir(join(temp, "voice"), "parakeet-cli.exe")
  if (from) for (const file of readdirSync(from).filter((f) => /^(parakeet-cli\.exe|parakeet\.dll|ggml.*\.dll)$/.test(f))) {
    copyFileSync(join(from, file), join(voice, file))
  }
  // On ARM the second one may not exist, because nothing needs it there
  const needed = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"]
  for (const dll of needed.filter((dll) => process.arch === "x64" || existsSync(join(runtime, dll)))) {
    copyFileSync(join(runtime, dll), join(engine, "llama", dll))
    copyFileSync(join(runtime, dll), join(voice, dll))
  }
  if (build.voice) copyFileSync(join(runtimeFolder("OpenMP"), "vcomp140.dll"), join(voice, "vcomp140.dll"))
}
if (build.voiceSource) {
  const source = findDir(join(temp, "voice"), "CMakeLists.txt")
  const made = join(temp, "voice-build")
  const off = ["BUILD_SHARED_LIBS", "WHISPER_BUILD_TESTS", "WHISPER_BUILD_SERVER", "WHISPER_SDL2", "GGML_NATIVE"]
  const options = [...off.map((name) => `-D${name}=OFF`), "-DCMAKE_BUILD_TYPE=Release"]
  if (process.platform === "win32") {
    // Microsoft's own compiler can't build this for ARM. Every ARM computer with Windows 11 has these instructions
    options.push("-G", "Ninja", "-DCMAKE_C_COMPILER=clang", "-DCMAKE_CXX_COMPILER=clang++")
    options.push("-DGGML_OPENMP=OFF", "-DGGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16")
  } else options.push("-DCMAKE_OSX_DEPLOYMENT_TARGET=13.3")
  const show = { stdio: ["ignore", "ignore", "inherit"] }
  execFileSync("cmake", ["-S", source, "-B", made, ...options], show)
  execFileSync("cmake", ["--build", made, "--config", "Release", "--target", "parakeet-cli", "-j", "4"], show)
  mkdirSync(join(engine, "voice"), { recursive: true })
  const cli = process.platform === "win32" ? "parakeet-cli.exe" : "parakeet-cli"
  copyFileSync(join(made, "bin", cli), join(engine, "voice", cli))
}
writeFileSync(stamp, version)
rmSync(temp, { recursive: true, force: true })
console.log("Engine is ready")
