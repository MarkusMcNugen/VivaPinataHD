// Vortex support for Viva Piñata, the 2007 Windows release. Vortex finds the game through its
// uninstall entry (or the standard folder), puts mods in the game's own folder, starts the game
// through its launcher, and lists Viva Piñata HD Setup as a tool: the setup gives the game the
// 4 GB of memory the HD textures need, which a mod manager cannot do. After Vortex removes a
// deployed XLiveLessNess, the records XLiveLessNess wrote into its folder go too.

const path = require("path");
const { fs, log, selectors } = require("@nexusmods/vortex-api");
const winapi = require("winapi-bindings");

const GAME_ID = "vivapinata";
const HIVE = "HKEY_LOCAL_MACHINE";
const UNINSTALL_LISTS = [
  "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
  "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
];
const STANDARD_FOLDER = "C:\\Program Files (x86)\\Microsoft Games\\Viva Pinata";
const GAME_EXE = "Viva Pinata.exe";
const LAUNCHER = "Startup.exe";

// One registry value, or undefined when the entry does not have it.
function value(key, name) {
  try {
    return winapi.RegGetValue(HIVE, key, name).value;
  } catch (err) {
    log("debug", "Viva Piñata: a registry value is missing", { key, name, error: err.message });
    return undefined;
  }
}

// The install folder of the first uninstall entry whose name contains "Viva Pi", or undefined.
function fromUninstallEntries() {
  for (const list of UNINSTALL_LISTS) {
    let found;
    try {
      winapi.WithRegOpen(HIVE, list, (hkey) => {
        for (const entry of winapi.RegEnumKeys(hkey)) {
          const key = `${list}\\${typeof entry === "string" ? entry : entry.key}`;
          const name = value(key, "DisplayName");
          const folder = value(key, "InstallLocation");
          if (found === undefined && typeof name === "string" && /viva pi/i.test(name) && folder) {
            found = folder;
          }
        }
      });
    } catch (err) {
      log("debug", "Viva Piñata: an uninstall list cannot be read", { list, error: err.message });
    }
    if (found !== undefined) {
      return found;
    }
  }
  return undefined;
}

function findGame() {
  const found = fromUninstallEntries();
  if (found !== undefined) {
    return Promise.resolve(found);
  }
  return fs.statAsync(path.join(STANDARD_FOLDER, GAME_EXE)).then(() => STANDARD_FOLDER);
}

const XLLN_FOLDER = "XLiveLessNess";
const XLLN_CONFIG = "xlln-config-1.ini";
const XLLN_RECORDS = path.join("profile", "title");
// The file Vortex puts in each folder it creates while deploying.
const VORTEX_FOLDER_TAG = "__folder_managed_by_vortex";

// Every file under `dir`, as paths relative to it.
async function filesUnder(dir) {
  const out = [];
  const pending = [""];
  while (pending.length > 0) {
    const rel = pending.pop();
    for (const name of await fs.readdirAsync(path.join(dir, rel))) {
      const child = path.join(rel, name);
      const stat = await fs.statAsync(path.join(dir, child));
      if (stat.isDirectory()) {
        pending.push(child);
      } else {
        out.push(child);
      }
    }
  }
  return out;
}

// After Vortex deploys or purges Viva Piñata: when the game folder's XLiveLessNess folder was
// made by Vortex, no longer has XLiveLessNess's config deployed in it, and has nothing in it but
// Vortex's folder tags and the records XLiveLessNess writes under profile\title while the game
// runs, the folder is removed. Any other file in it means someone else's XLiveLessNess, and the
// folder stays.
async function removeXllnRecords(api, profileId) {
  const state = api.getState();
  const profile = selectors.profileById(state, profileId);
  if (profile === undefined || profile.gameId !== GAME_ID) {
    return;
  }
  const discovery = selectors.discoveryByGame(state, GAME_ID);
  if (discovery === undefined || !discovery.path) {
    return;
  }
  const folder = path.join(discovery.path, XLLN_FOLDER);
  let files;
  try {
    files = await filesUnder(folder);
  } catch (err) {
    if (err.code !== "ENOENT") {
      log("warn", "Viva Piñata: the XLiveLessNess folder cannot be read", { folder, error: err.message });
    }
    return;
  }
  if (!files.includes(VORTEX_FOLDER_TAG) || files.includes(XLLN_CONFIG)) {
    return;
  }
  const records = files.filter((f) => path.basename(f) !== VORTEX_FOLDER_TAG);
  const other = records.filter((f) => !f.startsWith(XLLN_RECORDS + path.sep));
  if (other.length > 0) {
    log("info", "Viva Piñata: the XLiveLessNess folder stays, as it has files XLiveLessNess did not write", { folder, other });
    return;
  }
  try {
    await fs.removeAsync(folder);
    log("info", "Viva Piñata: removed the records XLiveLessNess wrote", { folder, records });
  } catch (err) {
    log("warn", "Viva Piñata: the records XLiveLessNess wrote cannot be removed", { folder, error: err.message });
  }
}

const RESHADE_FOLDER = path.join("VivaPinataHD", "reshade");
const RESHADE_DLL = "d3d9.dll";
// The files the bundled ReShade and the renderer write into its folder while the game runs:
// ReShade's settings, the mod's preset and ReShade's log.
const RESHADE_WRITES = ["ReShade.ini", "VivaPinataHD.ini", "ReShade.log"];

// After Vortex deploys or purges Viva Piñata: when the game folder's VivaPinataHD\reshade folder
// was made by Vortex and no longer has ReShade deployed in it, the files ReShade wrote while the
// game ran are removed, then that folder, and the VivaPinataHD folder above it, when nothing but
// Vortex's folder tags is left in them. Anything else there, such as screenshots taken with
// ReShade's key, stays.
async function removeReshadeWrites(api, profileId) {
  const state = api.getState();
  const profile = selectors.profileById(state, profileId);
  if (profile === undefined || profile.gameId !== GAME_ID) {
    return;
  }
  const discovery = selectors.discoveryByGame(state, GAME_ID);
  if (discovery === undefined || !discovery.path) {
    return;
  }
  const folder = path.join(discovery.path, RESHADE_FOLDER);
  let files;
  try {
    files = await filesUnder(folder);
  } catch (err) {
    if (err.code !== "ENOENT") {
      log("warn", "Viva Piñata: the ReShade folder cannot be read", { folder, error: err.message });
    }
    return;
  }
  if (!files.includes(VORTEX_FOLDER_TAG) || files.includes(RESHADE_DLL)) {
    return;
  }
  const removed = [];
  for (const name of RESHADE_WRITES.filter((n) => files.includes(n))) {
    try {
      await fs.removeAsync(path.join(folder, name));
      removed.push(name);
    } catch (err) {
      log("warn", "Viva Piñata: a file ReShade wrote cannot be removed", { file: path.join(folder, name), error: err.message });
    }
  }
  try {
    const left = (await filesUnder(folder)).filter((f) => path.basename(f) !== VORTEX_FOLDER_TAG);
    if (left.length > 0) {
      log("info", "Viva Piñata: the ReShade folder stays, as it has files ReShade did not write", { folder, removed, left });
      return;
    }
    await fs.removeAsync(folder);
    const parent = path.dirname(folder);
    const rest = (await filesUnder(parent)).filter((f) => path.basename(f) !== VORTEX_FOLDER_TAG);
    if (rest.length === 0) {
      await fs.removeAsync(parent);
    }
    log("info", "Viva Piñata: removed the files ReShade wrote", { folder, removed });
  } catch (err) {
    log("warn", "Viva Piñata: the ReShade folder cannot be cleared", { folder, error: err.message });
  }
}

function main(context) {
  context.registerGame({
    id: GAME_ID,
    name: "Viva Piñata",
    mergeMods: true,
    queryPath: findGame,
    queryModPath: () => ".",
    logo: "gameart.jpg",
    executable: () => LAUNCHER,
    requiredFiles: [GAME_EXE, LAUNCHER],
    supportedTools: [
      {
        id: "vivapinatahd-setup",
        name: "Viva Piñata HD Setup",
        logo: "gameart.jpg",
        executable: () => "VivaPinataHD-Setup.exe",
        requiredFiles: ["VivaPinataHD-Setup.exe"],
        relative: true,
      },
    ],
    details: {},
  });
  context.once(() => {
    const afterwards = async (profileId) => {
      await removeXllnRecords(context.api, profileId);
      await removeReshadeWrites(context.api, profileId);
    };
    context.api.onAsync("did-deploy", afterwards);
    context.api.onAsync("did-purge", afterwards);
  });
  return true;
}

module.exports = {
  default: main,
};
