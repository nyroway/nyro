import { Building2, ChevronRight } from "lucide-react";
import type { CatalogProvider, Resource } from "./api";
import type { Copy } from "./copy";
import { ProviderTile } from "./provider-logo";
import { modelName } from "./resource-fields";

export function ProviderCards({ catalog, credentials, models, term, c, onConnect, onBrowse, onManage }: {
  catalog: CatalogProvider[];
  credentials: Resource[];
  models: Resource[];
  term: string;
  c: Copy;
  onConnect: (provider: CatalogProvider) => void;
  onBrowse: (id: string) => void;
  onManage: (credential: Resource) => void;
}) {
  const configured = new Map(credentials.map(row => [row.id, row]));
  const counts = new Map<string, number>();
  for (const model of models) {
    const { provider } = modelName(model.id);
    counts.set(provider, (counts.get(provider) ?? 0) + 1);
  }
  const visible = catalog
    .filter(p => !term || p.id.toLowerCase().includes(term) || p.name.toLowerCase().includes(term)
      || p.models.some(model => model.toLowerCase().includes(term)))
    .sort((a, b) => Number(configured.has(b.id)) - Number(configured.has(a.id)));

  if (!visible.length) {
    return <div className="panel feedback"><Building2 /><strong>{term ? c.noResults : c.noResources}</strong></div>;
  }
  return (
    <div className="provider-grid">
      {visible.map(provider => {
        const credential = configured.get(provider.id);
        const titleId = `provider-name-${provider.id}`;
        return (
          <article key={provider.id} className={`card provider-card${credential ? "" : " unconfigured"}`} aria-labelledby={titleId}>
            <header>
              <ProviderTile provider={provider.id} size="lg" />
              <div>
                <h2 id={titleId}>{provider.name}</h2>
                <button type="button" className="catalog-link" aria-describedby={titleId} onClick={() => onBrowse(provider.id)}>
                  {c.modelsInCatalog(provider.models.length)}<ChevronRight aria-hidden="true" />
                </button>
              </div>
              {credential && <span className="chip ok"><i />{c.configured}</span>}
            </header>
            <footer>
              <span>{credential ? c.modelsAdded(counts.get(provider.id) ?? 0) : c.notConfigured}</span>
              <button
                type="button" className="button sm" aria-describedby={titleId}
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
