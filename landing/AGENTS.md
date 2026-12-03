# Maintaining the Sigma website

For a command example, start with the handler’s HELP in src/handlers/ and check the compiled command. For prose changes, edit the source guide listed in scripts/build-reference.py. The project skill `$sigma-cli-reference` describes how to refresh the derived reference and verify a command page.

Use landing/src/routes/ for pages and landing/src/lib/ for shared site code and data. For UI changes run `npm run check` and `npm run build` from landing/ after installing dependencies with `npm ci`. CI builds the site with `BASE_PATH=/sigma`; check links under that prefix when changing navigation.
