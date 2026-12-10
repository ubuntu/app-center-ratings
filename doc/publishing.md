# Publish Ratings through Charmhub

A Ratings release pairs an amd64 **charm revision** (`app-center-ratings`) with
an independently numbered **resource revision** (`ratings-image`). The `.charm`
contains the operator, not the Rust workload. [artifacts.yaml](../artifacts.yaml)
maps the [ratings rock](../ratings_rock/rockcraft.yaml) to the
[charm's OCI image resource](../charmcraft.yaml).

Choose the publication path before uploading anything:

- **Automated edge release:** [Publish to edge](../.github/workflows/publish_charm.yaml)
  targets `1.46/edge`. Check its run and the resulting Charmhub release before
  repeating any steps manually.
- **Resource upload only:** [CI](../.github/workflows/ci.yaml) builds and uploads
  a rock. It does not release it. Record the returned revision if you intend to
  use it in a [manual release](#4-release-an-explicit-charmresource-pair).
- **Manual publication:** use sections 2–4 for an approved release, skipping
  builds and uploads for revisions you have already verified.

Neither uploading nor releasing deploys to a Juju model. **PS7 staging currently
selects `latest/edge`, not `1.46/edge`.** Check the operations stack before
choosing a release target.

## 1. One-time publisher and CI setup

Ask the publisher for the required rights on the registered `app-center-ratings`
charm. Use a trusted workstation with Charmcraft 4.5 or newer on the 4.x track:

```sh
sudo snap install charmcraft --classic --channel=4.x/stable
charmcraft version
```

For an existing installation, use `sudo snap refresh charmcraft --channel=4.x/stable`
instead. The publisher and target cluster need access to Charmhub and its OCI
resource endpoints. Manual uploads do not require a separate GHCR push.

The two publishing workflows use **different Actions secrets**. GitHub's
`GITHUB_TOKEN` is not a Charmhub credential.

- `CHARMHUB_TOKEN` goes to the reusable `canonical/charm-ci` publish workflow.
  Provision it through the approved process for publishing and releasing this
  charm to `1.46/edge`. The upload-only example below is not a release token.
- `CHARMCRAFT_AUTH` is for the `publish` job in `ci.yaml`. To export a
  charm-scoped credential for that job with a 30-day lifetime:

  ```sh
  umask 077
  auth_dir=$(mktemp -d) &&
    charmcraft login --export="$auth_dir/ratings-charmhub.auth" \
      --charm=app-center-ratings \
      --permission=package-manage-revisions \
      --permission=package-view-revisions \
      --ttl=2592000
  ```

  Store the exported file's **contents** verbatim as `CHARMCRAFT_AUTH` using
  the approved secret-management process, then delete the file and temporary
  directory. This example does not request channel-release permission.

Restrict both secrets to trusted runs, rotate them before expiry, and never put
credentials in Git, logs or workflow artifacts.

## 2. Build and upload the operator

For manual publication, first ensure Charmhub has a compatible charm revision
that declares `ratings-image`. If you need a new one, run from the repository
root on a configured amd64 Charmcraft/LXD build host:

```sh
charmcraft pack
charmcraft login
charmcraft upload ./app-center-ratings_amd64.charm
```

Record the returned **charm revision** and source commit. Run `upload` alongside
`charmcraft.yaml`. If Charmcraft reports `Project not configured yet` after
server approval, check the revisions before retrying; the upload may have
succeeded.

```sh
charmcraft revisions app-center-ratings
```

Avoid `just publish` as a release shortcut: the [recipe](../justfile) contains
`--revision=X`, a fixed resource revision and a fixed channel.

## 3. Build and upload the workload image

### GitHub Actions

A push to `main` can trigger all three workflows. They do different things:

- [Integration tests](../.github/workflows/integration_test.yaml) uses
  `upload-image: artifact` and a disposable Juju deployment. The
  [smoke test](../tests/integration/README.md) uses the test cluster's local
  registry. This workflow does not itself release to Charmhub.
- [Publish to edge](../.github/workflows/publish_charm.yaml) calls the pinned
  `canonical/charm-ci` workflow `publish-artifacts.yml` with
  `integration-workflow-name: integration_test.yaml` and `channel: 1.46/edge`.
  It also accepts manual dispatch. Unlike the CI upload job, the caller has no
  `main`-only guard on dispatch. Select only a trusted, reviewed ref and verify
  the integration run for the intended commit. Treat this as a release, not a
  build check.
- [CI → Upload rock to Charmhub](../.github/workflows/ci.yaml) runs only on a
  push to `main` or a manual **Actions → CI → Run workflow** on `main`, not on
  pull requests. It needs `build`, not the separate `deny` job or integration
  workflow. It checks `CHARMCRAFT_AUTH`, packs `ratings_rock/` and passes the
  single `.rock` path from `steps.rockcraft.outputs.rocks` to
  `charmcraft upload-resource` with `--image` and `--format=json`.

For the CI upload, find the commit and **resource revision** in the run summary.
The job exposes `image-revision` and saves `ratings-image-revision.txt` and
`charmhub-resource.json` in `ratings-image-<full-commit-sha>`. This artifact is
upload metadata, not the rock. A rerun may create a new revision. Do not assume
that the edge workflow released the revision from this independent upload.

**Check the build result:** `ci.yaml` references `mock_server` at the repository
root, but the [mock server](../ratings_rock/mock_server/) is under `ratings_rock/`.
A failed `build` prevents the resource upload.

### Manual alternative

On a configured amd64 Rockcraft/LXD host, check that `version` in
[rockcraft.yaml](../ratings_rock/rockcraft.yaml) matches the package version in
[Cargo.toml](../ratings_rock/Cargo.toml). If they differ, run `just build` with
the [Rust prerequisites](../CONTRIBUTING.md#required-dependencies) and review
[the build script's](../ratings_rock/build.rs) manifest update **before**
packing. Rockcraft reads the manifest before compiling the crate.

From the repository root:

```sh
(cd ratings_rock && rockcraft pack)
```

Set `ROCK` to the exact path of the newly built `ratings_<version>_amd64.rock`
under `ratings_rock/`. Check the build output rather than picking an older file
by wildcard. Log in if needed, then upload the archive directly:

```sh
charmcraft login
charmcraft upload-resource app-center-ratings ratings-image \
  --image "${ROCK:?Set ROCK to the built .rock path}"
charmcraft resource-revisions app-center-ratings ratings-image
```

Use `--image`, not `--filepath` (a file resource). Charmcraft 4.5 supports OCI
archives without importing them into Docker. Record the actual returned resource
revision and source commit; the rock version is not a Charmhub revision.

If using the [Multipass lab](charming.md), `just rock` delegates to `just vm rock`.
The [VM recipe](../justfile.vm) copies `ratings_rock/` to
`/home/ubuntu/.cache/ratings/rock-src/` and calls `just build` there before
`rockcraft pack`. The copy does not include the root justfile. If that step
fails, use the direct build above; do not upload a leftover archive. After a
successful lab build, transfer the verified archive to the publishing host.
`just publish-rock` is **not** a build-only command: it attempts a transfer from
`ratings-lab` and an upload. `just vm ratings-image` targets the lab registry,
not Charmhub.

## 4. Release an explicit charm/resource pair

Inspect the approved channel and record its previous pair for rollback:

```sh
charmcraft status app-center-ratings
```

If the intended pair is already released there, skip the release command.
Otherwise confirm the integration results and compatibility of the exact pair.
Set `CHANNEL` to the approved `track/risk`, `CHARM_REVISION` to the operator
revision and `IMAGE_REVISION` to the `ratings-image` resource revision. Do not
infer either number from the other, a Git SHA, a version or an image digest.

```sh
charmcraft release app-center-ratings \
  --revision="${CHARM_REVISION:?Set the verified charm revision}" \
  --channel="${CHANNEL:?Set the approved channel}" \
  --resource="ratings-image:${IMAGE_REVISION:?Set the verified resource revision}"
charmcraft status app-center-ratings
```

Verify the channel, amd64 charm revision and attached `ratings-image` revision
in the status output. A channel can move; keep the pair and source commits in
the release record.

<a id="5-deploy-the-pinned-pair-through-the-operations-repository"></a>

## 5. Deploy through the operations repository

Follow the [PS7 staging procedure](deploy.md) to review the operations checkout,
apply an approved change and verify the deployed revisions.

The stack passes `local.ratings.charm`, `.ch` and `.rev` as `charm_name`,
`channel` and `revision`. Check the module source ref used by that stack as
well as the approved channel and charm revision. The current
[module inputs](../terraform/variables.tf) and [application](../terraform/main.tf)
**do not pin the image independently**. There is no `image_revision` input or
active `resources` map. Do not copy `ratings_image_revision` from the CI summary
into the stack or re-upload a resource solely to avoid revision zero.

For an image-only change, verify the released association and agree on a refresh
plan with operations. Moving a channel or changing the resource on an unchanged
charm revision does not by itself establish that Terraform will refresh the
workload. Review the plan before an approved apply, then verify the actual charm
and resource revisions, Juju readiness and the gRPC API. Do not use lab rollout
recipes against PS7.

Rebuild the rock for Rust or SQL migration changes; repacking the charm is not
sufficient. Restoring an older release **does not undo database migrations**.
Review [database migrations](database-migrations.md) before rollback.

## References

- [Artifact mapping](../artifacts.yaml) and [integration runner contract](../tests/integration/README.md#runner-contract)
- [Edge release workflow](../.github/workflows/publish_charm.yaml) and [resource upload workflow](../.github/workflows/ci.yaml)
- Charmcraft 4: [login](https://canonical.com/juju/docs/charmcraft/4/reference/commands/login/),
  [upload-resource](https://canonical.com/juju/docs/charmcraft/4/reference/commands/upload-resource/)
  and [release](https://canonical.com/juju/docs/charmcraft/4/reference/commands/release/).
  Use `charmcraft help <command>` for the installed version.
