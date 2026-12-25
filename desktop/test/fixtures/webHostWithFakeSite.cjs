// The built Web Host with its network replaced: every HTTPS request of its page goes to the site of the test.
// Never chatgpt.com. The test owns AKRA_FIXTURE_SITE, so the site outlives a killed Web Host.
const { app } = require("electron");

const site = new URL(process.env.AKRA_FIXTURE_SITE);
app.on("session-created", session => {
  // The app's own default session has no page here. Both sessions stay offline.
  session.protocol.handle("https", async request => {
    const { pathname, search, origin } = new URL(request.url);
    if (origin !== "https://chatgpt.com") return new Response(null, { status: 404 });
    const response = await fetch(new URL(pathname + search, site), {
      method: request.method, ...(request.method === "POST" && { body: await request.text() }),
    });
    return new Response(response.body, { status: response.status, headers: { "content-type": response.headers.get("content-type") } });
  });
});
require("../../out/main/index.js");
