# Report server

The app's "Report a problem" page sends reports here. This small Cloudflare Worker files each
one as an issue in a private GitHub repository. Only the person who sent a report sees its
state and the answers, and only they can cancel it.

- `POST /reports` creates a report and returns its number and a key.
- `GET /reports/<id>?key=…` returns its state and the owner's comments, which are the answers.
- `POST /reports/<id>/cancel` closes it with the label `iptal`.

Answers are plain comments written on the issue in GitHub, on the website or in the phone
app. Closing the issue shows it as "Solved" in the app.

## Setup

1. Create a private repository for the reports, e.g. `anl-record-raporlar`, and set `REPO`
   in `wrangler.toml` to it.
2. Create a fine-grained GitHub token that can reach only that repository, with the permission
   **Issues: Read and write** and nothing else.
3. With a free Cloudflare account, in this folder:

   ```
   npx wrangler login
   npx wrangler secret put GITHUB_TOKEN
   npx wrangler secret put REPORT_SECRET
   npx wrangler deploy
   ```

   - For `GITHUB_TOKEN`, paste the token from step 2.
   - For `REPORT_SECRET`, type any long random text. Changing it later invalidates the keys
     of earlier reports.
4. Put the address that `deploy` prints into `SERVER` in `app/src-tauri/src/report.rs`.

The server allows at most 5 new reports per minute from one address. A message must be 10
to 4000 characters long.
