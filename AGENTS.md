# Contributing safely

- Test only the happy path for new functionality. Never test edge cases or refine a working feature. When either need comes up, record it in [FOLLOW-UP-ITEMS.md](FOLLOW-UP-ITEMS.md) with a unique ID, a concise description and why it matters. Leave the work deferred.
- Keep each change small enough to exercise end to end. Start with the shortest path a newcomer can follow. Explain permissions and consequences before an action changes files or runs work.
- Treat this repository, its history, issues, logs, pull requests and packages as public. Use fictional projects in examples. Never store credentials, internal names, real machine settings, private links or raw job output.
- Use a worktree for changes. Use only the happy-path build and test steps in README.md. Only run live checks against an authorized, isolated private test project. Never use production changes as tests.
- Write for junior developers. Document every exported or public function with its purpose, inputs, return value and errors. Explain how to reproduce a reported issue.
- Native and container installations each serve one administrative owner. Keep the manager independent of the desktop window. Protect personal files, credentials and other runners when testing cleanup.
