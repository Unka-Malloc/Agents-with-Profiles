# Positioning

AwP — Agents-With-Profiles — is the profile and behavior layer that composes a base agent specification with declarative profiles (model, effort, instructions, working directory, environment, MCP servers, and dispatch settings). It materializes virtual agents and session/turn semantics; it does not own profile custody.

## Direct dependencies

- **A4AA (Adapter For All Agents)** — supplies base agent specifications, protocol lanes, transports, and session primitives. AwP depends on A4AA.
