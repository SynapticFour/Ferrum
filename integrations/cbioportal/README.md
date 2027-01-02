# The reads behind a variant in cBioPortal

A prototype. cBioPortal shows a variant; with this, a click on it opens the sequencing reads behind
it. The BAM files stay encrypted in Ferrum, and only people with access see them.

| Part | What it does |
|---|---|
| `add_reads_links.py` | adds a column with a link to a study's mutation file, before the import |
| `viewer/cbioportal-links.js` | cBioPortal shows that column as text; this makes a link of it |
| `viewer/` (the page) | signs the person in, asks Ferrum for the region, and shows it with igv.js |
| a workspace in Ferrum | one for each study: its members may see the reads |

The code of cBioPortal is not changed. The link holds no secret and gives no access. Everything in
it stands after the `#`, so it is not sent to any web server.

## Set it up

1. **Ferrum**: an image with visa verification and workspaces, `-full-infra`. Name the address of the
   page in `security.allowed_origins`. Make a workspace for the study, upload each BAM file with its
   `.bai` into it (`workspace_id`), and add the people as `viewer`.
2. **The page**: put `viewer/` and `igv.min.js` (npm package `igv`, 3.9.0) on a web server over https,
   and fill in `config.json`: the address of Ferrum, the sign-in of the ga4gh-infra broker, and the
   reference genomes. Name the page in the broker's `allowed_return_url_origins`.
3. **The study**: list the samples and the ids of their files in `samples.tsv`, then
   `add_reads_links.py --study FOLDER --samples samples.tsv --viewer https://reads.example.org/`,
   and import the study as usual.
4. **cBioPortal**: a file with `{"custom_js_urls": "https://reads.example.org/cbioportal-links.js"}`,
   and in `application.properties`:

   ```
   frontend.config=/path/to/that-file.json
   skin.mutation_table.namespace_column.show_by_default=true
   ```

   cBioPortal waits for this script: if its address does not answer, cBioPortal shows an empty page.
   Put both behind the same web server.

With `"GRCh37": "hg19"` in `config.json`, igv.js loads the public reference genome from igv.org. With
a genome of your own, `{"id": "...", "fastaURL": "...", "indexURL": "..."}`, the page talks to nobody
but itself, Ferrum and the address of that genome.

## What has been tried

On 2 January 2027, with `test/run.sh small`, in Chrome, with invented reads: open the link, sign in
through ga4gh-infra, be refused, get access to the workspace, see tumour and normal. The page counted
13 of 37 reads with the variant in the tumour and 0 of 37 in the normal. The files were encrypted.

**Not tried yet: a real cBioPortal.** Secrets of its CI were exposed on 22 and 23 December 2026, so the
test waits for an image that is known to be clean. How it shows the column and loads the script was read in its
source (frontend of 14 December 2026), not seen. Also open: CRAM files, and whole genomes.
