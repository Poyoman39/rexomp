# Ask agent is optional

Decided: the ask agent is opt-in through `ask.enabled`, default false; enabled, it opens only on demand (`/rx-ask`, `rexomp ask`, the Ask button), in its own tab (see [`agent-tabs.md`](agent-tabs.md)), never routed to automatically by the master. Disabled, `rexomp ask` refuses and the Ask button of the `actions` template is hidden.
