# Contributing to GitterUp

Thank you for helping. Bug reports, questions and pull requests are all welcome.

## Before you start

- **Found a bug or have an idea?** Open an issue. Say what you did, what you expected and what happened instead. Remove tokens, private repository names and computer names from anything you paste.
- **Planning a large change?** Open an issue first, so we can agree on the approach before you spend time on it.

## Make a change

1. Fork this repository and create a branch.
2. Follow [Build from Source](README.md#build-from-source) to build the interface and the manager.
3. Keep the change small and focused on one thing.
4. Run the tests:

   ```sh
   (cd ui && npm ci && npm run check && npm run build)
   cargo test --locked
   node tests/project-workflow.mjs
   ```

5. Open a pull request and fill in the template.

A maintainer has to approve each run of the automatic checks for outside contributors, so they may not start right away. The checks run on GitHub's own Linux computers. Never point this repository's workflows at a self-hosted runner.

## Licensing

- GitterUp is released under the [GNU Affero General Public License, version 3](LICENSE).
- You keep the copyright to your contribution. By submitting it, you license it to everyone under the [MIT License](https://opensource.org/license/mit), and you confirm that you have the right to do so.

The MIT License lets Briskhaven Labs LLC include your contribution in GitterUp under the AGPL and use it in its other products, including ones that are not open source.

If you include work written by someone else, say so in the pull request and name its license.
