# Serveur MCP et connexion de Claude (OAuth)

CyclAI expose un serveur **MCP** (Model Context Protocol, transport « streamable HTTP ») sur le processus API (`cyclai serve-api`, port 3001, publié par Tailscale Funnel sur 8443). Claude web / mobile s'y connecte comme « connecteur personnalisé » et s'authentifie en **OAuth 2.1**.

Principe : *le moteur calcule, l'agent choisit et explique.* Les règles dures (rampe de CTL, plancher de TSB, jours intenses consécutifs, jour de repos) sont appliquées côté serveur ; une proposition est stockée `proposed` et c'est l'utilisateur qui la confirme dans le dashboard. **Aucun outil ne supprime quoi que ce soit.**

## Mise en route

1. Définir l'URL publique dans `.env` (annoncée dans les métadonnées OAuth) :
   ```
   PUBLIC_BASE_URL=https://<machine>.<tailnet>.ts.net:8443
   ```
2. Définir le mot de passe de la page de consentement (12 caractères minimum) :
   ```bash
   docker compose exec cyclai-api cyclai oauth set-password
   ```
3. Dans Claude : *Paramètres → Connecteurs → Ajouter un connecteur personnalisé*, URL `https://<machine>.<tailnet>.ts.net:8443/mcp`.
4. Claude s'enregistre seul (*dynamic client registration*), ouvre la page d'autorisation de CyclAI ; saisir le mot de passe et cliquer **Autoriser**. Il faut le ressaisir seulement si l'accès a expiré ou a été révoqué (voir ci-dessous), pas à chaque appel.

## Gestion des accès

```bash
cyclai oauth list                  # connecteurs enregistrés, dernière utilisation
cyclai oauth revoke <client_id>    # ou `all` : les jetons cessent de fonctionner immédiatement
cyclai oauth set-refresh-days 90   # inactivité maximale avant ré-autorisation (défaut 90 j)
```

- Jeton d'accès : 1 h. Jeton de rafraîchissement : **rotatif** (chaque usage en émet un nouveau et fait glisser la fenêtre d'inactivité de 90 jours). Rejouer un ancien jeton révoque tous les jetons du connecteur.
- Codes et jetons ne sont stockés que sous forme de SHA-256 ; le mot de passe en argon2.
- 5 mots de passe erronés verrouillent la page de consentement 15 minutes.
- Chaque appel d'outil est journalisé dans `mcp_audit` (client, outil, arguments, résultat).
- Limites : 120 appels/min par connecteur, dont 20/min pour les outils d'écriture (`rate_limited` avec délai d'attente).

## Portées (scopes)

| Scope | Donne accès à |
|---|---|
| `cyclai:read` | tout ce qui lit ou simule |
| `cyclai:propose` | `propose_session`, `set_availability`, `mark_session_skipped`, `log_checkin`, `set_coach_note`, `set_activity_bilan`, `link_activity_to_session`, `add_journal_memo`, `add_event`, `propose_ftp` |

`tools/list` ne montre que les outils autorisés par les scopes du jeton.

## Outils

| Outil | Scope | Rôle |
|---|---|---|
| `get_status` | read | Synthèse 7 j, charge 14 j, calendrier, note du coach |
| `get_athlete_profile` | read | FTP, zones, forme, objectifs |
| `get_rules` | read | Règles dures appliquées par le serveur |
| `get_load_history` | read | Série TSS / CTL / ATL / TSB |
| `list_activities`, `get_activity` | read | Sorties réalisées (`indoor`, `power_source`, `has_hr`…) |
| `search_workouts`, `get_workout` | read | Bibliothèque de séances (Zwift…), IF/TSS/zones calculés au FTP courant |
| `get_plan` | read | Séances du calendrier et leur statut |
| `get_availability` | read | Temps disponible jour par jour |
| `get_ride_envelope` | read | Scénarios de sortie possibles un jour donné, faisabilité vs règles |
| `project_load` | read | Simulation de charge et violations (n'écrit rien) |
| `get_daily_briefing` | read | Point du jour en un appel : forme, sorties récentes, sorties sans bilan, séances manquées, calendrier, records de puissance, check-ins, note |
| `get_power_bests` | read | Meilleures puissances 15 s – 60 min : fenêtre récente, fenêtre précédente, tout temps |
| `get_coach_journal` | read | Historique des messages du jour et des notes de l'agent |
| `get_events` | read | Objectifs à venir (`days_until`, priorité A/B/C) |
| `get_ftp_estimate` | read | FTP impliqué par les meilleurs 20/30/60 min, comparé au FTP actuel |
| `get_sync_status` | read | Avancement de la synchronisation en cours (ou de la dernière) |
| `sync_activities` | propose | Lance une synchronisation incrémentale en arrière-plan (sans effet si une est déjà en cours) ; suivre avec `get_sync_status` |
| `add_journal_memo` | propose | Note pour soi-même, relue les jours suivants |
| `add_event` | propose | Ajoute un objectif (l'utilisateur peut le supprimer) |
| `propose_ftp` | propose | Propose un FTP ; l'utilisateur l'applique ou le refuse |
| `set_activity_bilan` | propose | Écrit (ou remplace) le bilan d'une sortie, signé par `author` |
| `link_activity_to_session` | propose | Rattache une sortie à une séance que le rapprochement automatique a ratée |
| `propose_session` | propose | Propose une séance (`workout_id` ou `free_ride_budget`, avec jusqu'à 3 `alternatives`) ; statut `proposed` |
| `set_availability` | propose | Exception de disponibilité (jour ou plage) |
| `mark_session_skipped` | propose | Marque une séance à venir comme passée |
| `log_checkin` | propose | Ressenti du jour |
| `set_coach_note` | propose | Message affiché en haut du dashboard |

Chaque outil appelle en interne la route `/api/v1` correspondante : mêmes validations, mêmes règles, mêmes limites que l'API REST (voir `API.md`).

## Routine quotidienne pilotée par l'IA

CyclAI ne planifie rien : c'est l'agent qui décide quand regarder. Exemple de consigne à programmer une fois par jour côté Claude (tâche planifiée, avec le connecteur CyclAI) :

> 0. `sync_activities`, puis `get_sync_status` jusqu'à `running: false` (si `error` est présent, continue avec les données déjà en base et signale-le dans ta note).
> 1. `get_daily_briefing`.
> 2. Pour chaque sortie de `activities_without_bilan` : `get_activity`, puis `set_activity_bilan` (2-4 phrases, `author` = ton nom). Compare avec `planned.comparison` quand la sortie était prévue ; si elle ne l'était pas, dis-le.
> 3. Pour chaque entrée de `missed_sessions` : si une sortie récente non prévue correspond (`planned_id` nul, jour proche), `link_activity_to_session` ; sinon `mark_session_skipped`.
> 4. Évalue la forme (TSB, CTL, check-ins, tendance `power_bests`) et les séances à venir ; au besoin `propose_session`.
> 4bis. Relis `journal` (ne te répète pas) et `events` : une échéance proche change la donne (montée en charge, affûtage, récupération). Si `ftp.estimate.suggested_ftp_w` est présent et qu'aucune proposition n'est en attente, `propose_ftp` avec les efforts comme justification.
> 5. Laisse-toi une note avec `add_journal_memo` si quelque chose doit être suivi demain, puis termine par `set_coach_note` : un message du jour court (1000 caractères max) : où en est la forme, ce qui est prévu, un conseil.

Le bilan écrit par l'agent remplace celui du bouton « Générer le bilan » (et inversement) ; l'utilisateur garde la main : propositions à valider, règles dures appliquées côté serveur, aucune suppression.

## Erreurs

Un échec d'outil renvoie `isError: true` et un contenu structuré :

```json
{ "code": "rule_violation", "message": "…", "hint": "…", "details": { … } }
```

Codes : `invalid_argument`, `not_found`, `conflict`, `rule_violation`, `forbidden`, `insufficient_scope`, `rate_limited`, `internal_error`.

## Endpoints

| Chemin | Rôle |
|---|---|
| `POST /mcp` | JSON-RPC 2.0 (`initialize`, `ping`, `tools/list`, `tools/call`) |
| `/.well-known/oauth-protected-resource` | Métadonnées de la ressource (RFC 9728) |
| `/.well-known/oauth-authorization-server` | Métadonnées du serveur d'autorisation (RFC 8414) |
| `POST /oauth/register` | Enregistrement dynamique de client (RFC 7591), clients publics |
| `GET/POST /oauth/authorize` | Page de consentement (PKCE S256 obligatoire) |
| `POST /oauth/token` | `authorization_code` et `refresh_token` |

Pour les scripts et les tests, `/mcp` accepte aussi un JWT RS256 d'une clé `cyclai api-key` (clé `write` = les deux scopes, clé `read` = lecture seule).
