// Writes update.json, which installed apps read to find the newest version. Args: the folder with the files, the version
import { createHash } from "node:crypto"
import { readFileSync, writeFileSync } from "node:fs"
import { join } from "node:path"

const [folder, version] = process.argv.slice(2)
const { version: built } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"))
// Otherwise the installed app would think there is always something newer
// A test version is called 0.5.1-test1
if (version.split("-")[0] !== built) throw new Error(`The tag says ${version}, but the app is ${built}`)

const about = (file) => {
  const bytes = readFileSync(join(folder, file))
  return { file, size: bytes.length, sha256: createHash("sha256").update(bytes).digest("hex") }
}
// Versions before 0.4.0 look for an Ardent.app in the disk image, so updates on a Mac come from one that has it
const list = {
  version: built,
  windows: about("Entopia-Windows.exe"),
  windowsArm: about("Entopia-Windows-ARM.exe"),
  mac: about("Ardent-Mac.dmg"),
}
writeFileSync(join(folder, "update.json"), JSON.stringify(list, null, 2))
console.log(list)
