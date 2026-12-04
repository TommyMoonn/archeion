// Compiled inside the disposable copy of the supplied renderer's book module.
// Probe fixtures contain UTF-8 primary XHTML with no resources requiring decode.
impl Book {
    pub fn from_publication(publication: &mut Publication) -> Result<Self> {
        let title = publication
            .source_metadata()
            .title
            .clone()
            .unwrap_or_default();
        let documents = publication
            .spine()
            .iter()
            .filter(|item| item.linear)
            .map(|item| {
                let id = item
                    .reading_resource
                    .as_ref()
                    .map_err(|why| anyhow::anyhow!("{why:?}"))?;
                let resource = publication.resource(id).context("Missing manifest item")?;
                ensure!(
                    resource.media_type == "application/xhtml+xml",
                    "Probe requires XHTML"
                );
                let member = resource
                    .local_path()
                    .map_err(|why| anyhow::anyhow!("{why:?}"))?;
                Ok((id.clone(), member.to_owned()))
            })
            .collect::<Result<Vec<_>>>()?;
        let chapters = documents
            .into_iter()
            .map(|(id, member)| {
                let bytes = publication.read_resource(&id)?;
                parse_chapter(&member, std::str::from_utf8(&bytes)?)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            title,
            chapters,
            images: HashMap::new(),
            toc: Vec::new(),
            warnings: Vec::new(),
        })
    }
}
