# Responsive UI

Decided: Rexomp's terminal UIs never block on input. Their drawing loop never runs a subprocess or a network call: git, gh, Rex and Notion are read on background threads that send their results back, and the loop redraws as soon as one arrives. A click or a key changes the screen at once from cached data, and a spinner shows while details or an action are still running.
