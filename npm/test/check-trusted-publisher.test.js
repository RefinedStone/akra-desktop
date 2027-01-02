import test from "node:test";
import assert from "node:assert/strict";
import { checkTrustedPublisher } from "../scripts/check-trusted-publisher.mjs";

const env = {
  ACTIONS_ID_TOKEN_REQUEST_TOKEN: "fixture-request",
  ACTIONS_ID_TOKEN_REQUEST_URL: "https://pipelines.actions.githubusercontent.com/token?api-version=2",
};

test("only the GitHub issuer receives the request credential and npm receives the identity", async () => {
  const calls = [];
  const result = await checkTrustedPublisher(env, async (url, options) => {
    assert.equal(options.redirect, "error");
    calls.push([String(url), options.method, options.headers.authorization]);
    return Response.json(calls.length === 1 ? { value: "fixture-identity" } : { token: "fixture-exchange" });
  });
  assert.equal(result, undefined);
  assert.deepEqual(calls, [
    [env.ACTIONS_ID_TOKEN_REQUEST_URL + "&audience=npm%3Aregistry.npmjs.org", "GET", "Bearer fixture-request"],
    ["https://registry.npmjs.org/-/npm/v1/oidc/token/exchange/package/@refinedstone%2fakra", "POST", "Bearer fixture-identity"],
  ]);
});

test("reject an unrelated issuer and fail closed on either rejected or incomplete response", async () => {
  for (const url of ["https://actions.githubusercontent.com.example.org/", "http://pipelines.actions.githubusercontent.com/"]) {
    await assert.rejects(checkTrustedPublisher({ ...env, ACTIONS_ID_TOKEN_REQUEST_URL: url }, () => assert.fail("unexpected request")), /Invalid GitHub/);
  }
  for (const failure of [1, 2]) {
    for (const status of [200, 403]) {
      let calls = 0;
      await assert.rejects(checkTrustedPublisher(env, async () => {
        if (++calls === failure) return Response.json({ message: "private fixture" }, { status });
        return Response.json({ value: "fixture-identity" });
      }), status === 200 ? /Missing credential/ : /Credential exchange failed/);
      assert.equal(calls, failure);
    }
  }
});
