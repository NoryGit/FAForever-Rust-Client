import { join } from "node:path";

import { downloadVerified } from "./download-verified.mjs";

// Keep this aligned with the official Java client. Since 3.4.2 the adapter's
// debug and info windows are Swing, which is part of the JDK, so one jar runs
// everywhere: the release still publishes it as `-win`, `-linux` and `-nojfx`
// for clients that know only those names, but the plain
// `faf-ice-adapter-<version>.jar` is the one to take from now on. Releases
// before 3.4.2 have no plain jar, so an override to one of them will 404.
const pinnedVersion = "3.4.2";
const pinnedSha256 = "b54b8b6fe798830ef39eb6c385eab6f430cfda0321a75412c4bf1eadfc88b19c";

if (process.env.FAF_ICE_ADAPTER_JAR || process.env.FAF_SKIP_ICE_ADAPTER_DOWNLOAD === "1") {
  process.exit(0);
}
if (process.env.FAF_FAKE_AUTH && !process.env.FAF_REAL_LOBBY) {
  process.exit(0);
}

const version = process.env.FAF_ICE_ADAPTER_VERSION || pinnedVersion;
const asset = `faf-ice-adapter-${version}.jar`;
const expectedSha256 = process.env.FAF_ICE_ADAPTER_SHA256
  || (version === pinnedVersion ? pinnedSha256 : "");
if (!expectedSha256) {
  throw new Error(
    "FAF_ICE_ADAPTER_SHA256 is required when FAF_ICE_ADAPTER_VERSION overrides the pinned release",
  );
}

const target = join(process.cwd(), "natives", "java-ice-adapter", "faf-ice-adapter.jar");
const url = `https://github.com/FAForever/java-ice-adapter/releases/download/${version}/${asset}`;

try {
  const downloaded = await downloadVerified({
    label: "Java ICE adapter",
    url,
    target,
    expectedSha256,
  });
  console.log(`[java-ice] ${downloaded ? "Downloaded and verified" : "Verified"} ${asset}`);
} catch (error) {
  console.error(`[java-ice] ${error.message}`);
  process.exitCode = 1;
}
