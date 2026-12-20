import { pathToFileURL } from "node:url";

// Probe the package-specific exchange before any registry mutation. npm obtains
// its own credentials for each write. Neither response is printed or persisted.
export async function checkTrustedPublisher(env, request) {
  const issuer = new URL(env.ACTIONS_ID_TOKEN_REQUEST_URL);
  if (issuer.protocol !== "https:" || !issuer.hostname.endsWith(".actions.githubusercontent.com") ||
      issuer.username || issuer.password || issuer.port || !env.ACTIONS_ID_TOKEN_REQUEST_TOKEN) {
    throw new Error("Invalid GitHub Actions OIDC endpoint");
  }
  issuer.searchParams.set("audience", "npm:registry.npmjs.org");
  async function credential(url, method, token, field) {
    const response = await request(url, {
      method,
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
      headers: { accept: "application/json", authorization: `Bearer ${token}` },
    });
    if (!response.ok) throw new Error("Credential exchange failed");
    const value = (await response.json())?.[field];
    if (typeof value !== "string" || !value.trim()) throw new Error("Missing credential");
    return value;
  }
  const identity = await credential(issuer, "GET", env.ACTIONS_ID_TOKEN_REQUEST_TOKEN, "value");
  await credential("https://registry.npmjs.org/-/npm/v1/oidc/token/exchange/package/@refinedstone%2fakra",
    "POST", identity, "token");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    await checkTrustedPublisher(process.env, fetch);
  } catch {
    console.error("GitHub OIDC exchange for @refinedstone/akra failed. Check the npm trusted publisher and npm-release environment.");
    process.exitCode = 1;
  }
}
