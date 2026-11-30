# One session per project

Decided for rexomp-next (`docs/architecture.md` §5.4, §12.4): a project may have several live masters, as tabs of one Rex session or in several sessions, each registered in the project state. A project is identified by its main git root, not by a session, and each report reaches exactly one master.

## Superseded: rexomp 0.x

Still how rexomp 0.x works, until the cutover to rexomp-next.

Each Rex session maps to exactly one project, the repository rexomp was launched from (for example `my-app`), and each project to exactly one session. This is why the session is named `<project> - rexomp`.
