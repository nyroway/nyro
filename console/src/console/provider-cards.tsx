import { Building2, ChevronRight } from "lucide-react";
import type { Resource } from "./api";
import type { Copy } from "./copy";
import { ProviderTile } from "./provider-logo";
import { isGeneratedCustomId, providerLabel, type ProviderOption } from "./resource-fields";

export function ProviderCards({ providers, term, c, onConnect, onBrowse, onManage }: {
  providers: ProviderOption[];
  term: string;
  c: Copy;
  onConnect: (provider: ProviderOption) => void;
  onBrowse: (id: string) => void;
  onManage: (credential: Resource) => void;
}) {
  const visible = providers.filter(p => !term || p.id.includes(term) || p.name.toLowerCase().includes(term)
    || p.addedModels.some(model => model.toLowerCase().includes(term))
    || p.catalog?.models.some(model => model.id.toLowerCase().includes(term)));

  if (!visible.length) {
    return <div className="panel feedback"><Building2 /><strong>{term ? c.noResults : c.noResources}</strong></div>;
  }
  return (
    <div className="provider-grid">
      {visible.map(provider => {
        const { credential, catalog } = provider;
        const titleId = `provider-name-${provider.id}`;
        const showIdSubtitle = Boolean(credential?.api_base && !isGeneratedCustomId(provider.id) && provider.name !== provider.id);
        const idLabel = showIdSubtitle ? `provider-id-${provider.id}` : undefined;
        const description = idLabel ? titleId + " " + idLabel : titleId;
        return (
          <article key={provider.id} className={`card provider-card${credential ? "" : " unconfigured"}`} aria-labelledby={titleId} aria-describedby={idLabel}>
            <header>
              <ProviderTile provider={credential?.api_base ? provider.name : provider.id} kind={credential?.api_base ? "custom" : "model"} size="lg" />
              <div>
                <h2 id={titleId}>{provider.name}</h2>
                {idLabel && <small className="provider-id" id={idLabel}>{provider.id}</small>}
                <button type="button" className="catalog-link" aria-describedby={description}
                  aria-label={catalog ? undefined : c.addModelsFor(providerLabel(provider))} onClick={() => onBrowse(provider.id)}>
                  {catalog ? c.modelsInCatalog(catalog.models.length) : c.addModels}<ChevronRight aria-hidden="true" />
                </button>
              </div>
              {credential && <span className="chip ok"><i />{c.configured}</span>}
            </header>
            <footer>
              <span>{credential ? c.modelsAdded(provider.addedModels.length) : c.notConfigured}</span>
              <button
                type="button" className="button sm" aria-describedby={description}
                onClick={() => credential ? onManage(credential) : onConnect(provider)}
              >
                {credential ? c.manageProvider : c.connectNow}
              </button>
            </footer>
          </article>
        );
      })}
    </div>
  );
}
