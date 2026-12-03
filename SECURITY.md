# Security Policy

## Supported versions

Security fixes are prepared in private, then go through the normal integration and promotion
process and ship with the next release. Only the latest published release (Git tag `v*`, its
GitHub release assets and the matching npm package) is supported. Older releases do not get fixes.

Akra Desktop (`desktop/`) has no packaged release yet; it runs from source.

## Reporting a vulnerability

Do not report a vulnerability in a public issue, pull request or discussion.

- If private vulnerability reporting is enabled for this repository, open a draft security
  advisory in the **Security** tab:
  <https://github.com/RefinedStone/akra-desktop/security/advisories/new>.
- Otherwise, open a public issue titled `Security contact request` that contains no details of the
  vulnerability. The owner replies there with a private channel, and you send the details only
  through that channel.

Include the affected version or commit, the steps to reproduce, and the impact you expect. Do not
include real credentials or tokens in the report; use placeholders.

## What to expect

- The owner confirms receipt and gives a first assessment as soon as practical.
- A confirmed issue is fixed in a private branch or advisory, then released. The advisory is
  published after the fix is available.
- If the report is not accepted, the owner explains why.
