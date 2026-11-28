# Security policy

SaveBridge reads files people download from strangers and runs a small local
server for its window, so security reports are welcome and taken seriously.

## Reporting a vulnerability

Please don't open a public issue. Report it privately through GitHub: on the
repository's **Security** tab, choose **Report a vulnerability**. Include what
you did, what happened, and a sample file or script if you have one.

You should hear back within a week. Once a fix is out, the report is credited
in the release notes unless you'd rather it wasn't.

## Supported versions

Fixes go into the latest release and the `main` branch.

## In scope

- A save, image, index or manifest that crashes SaveBridge, makes it use
  unbounded memory, or makes it read or write outside the save and the chosen
  destination.
- Anything that lets a web page, another user or another program drive the
  window's local server without its session key.
- Ways to make SaveBridge lose or corrupt a save while reporting success.
- Anything that exposes keys a user loaded.

## Already tested

[docs/SECURITY-REVIEW.md](docs/SECURITY-REVIEW.md) lists what has been attacked
so far, what was found and fixed, and the known limits.
