use freya::query::{Query, QueryCapability, UseQuery, use_query};
use oneclient_core::{LauncherError, TermsDocument, fetch_oneforall_terms, fetch_terms};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TermsKeys {
    pub meta_url_base: String,
    pub oneforall: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TermsQuery(bool);

impl QueryCapability for TermsQuery {
    type Ok = TermsDocument;
    type Err = LauncherError;
    type Keys = TermsKeys;

    async fn run(&self, _keys: &Self::Keys) -> Result<Self::Ok, Self::Err> {
        let state = crate::launcher::state()?;
        if self.0 {
            fetch_oneforall_terms(&state.services.requester).await
        } else {
            fetch_terms(&state.services.requester).await
        }
    }
}

pub fn use_terms() -> UseQuery<TermsQuery> {
    use_provider_terms(false)
}

pub fn use_oneforall_terms() -> UseQuery<TermsQuery> {
    use_provider_terms(true)
}

fn use_provider_terms(oneforall: bool) -> UseQuery<TermsQuery> {
    let meta_url_base = super::use_meta_url_key();

    use_query(Query::new(TermsKeys { meta_url_base, oneforall }, TermsQuery(oneforall)))
}

pub fn terms_document(query: &UseQuery<TermsQuery>) -> Option<TermsDocument> {
    super::state::settled_or_loading(query)
}

pub fn terms_error(query: &UseQuery<TermsQuery>) -> Option<String> {
    super::state::query_error(query)
}

pub fn terms_is_loading(query: &UseQuery<TermsQuery>) -> bool {
    super::state::query_is_loading(query)
}
