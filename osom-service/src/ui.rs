use dioxus::prelude::*;

pub fn page() -> String {
    let body = dioxus_ssr::render_element(rsx! {
        head {
            meta {charset:"utf-8"}
            meta {name:"viewport",content:"width=device-width, initial-scale=1"}
            title {"OsomAPI · Endpoint console"}
            link {rel:"icon",href:"/assets/osom.svg",r#type:"image/svg+xml"}
            link {rel:"stylesheet",href:"/assets/admin.css"}
            script {src:"/assets/admin.js",defer:true}
        }
        body {
            header {
                div {class:"brand",span {class:"mark","aria-hidden":"true"} "OsomAPI"}
                nav {id:"menu",hidden:true,"aria-label":"Console",
                    button {"data-tab":"endpoints","Endpoints"}
                    button {"data-tab":"history","Attempt history"}
                    button {"data-tab":"providers","LLM connections"}
                }
                div {class:"prefs",
                    button {id:"language",r#type:"button","aria-label":"Switch to Polish","PL"}
                    div {class:"theme-picker",
                        span {id:"theme-icon","aria-hidden":"true","◐"}
                        select {id:"theme","aria-label":"Theme",
                            option {value:"auto","Auto"}
                            option {value:"light","Light"}
                            option {value:"dark","Dark"}
                        }
                    }
                }
                button {id:"logout",hidden:true,title:"Lock console","aria-label":"Lock console","Lock console"}
            }
            main {
                section {id:"login",class:"sheet",
                    span {class:"eyebrow","Administration"}
                    h1 {"Open your console"}
                    p {"Manage incoming data, map fields to columns and investigate failed requests."}
                    form {id:"login-form",
                        label {"Admin token" input {id:"admin-token",r#type:"password",required:true,autocomplete:"current-password"}}
                        small {"Use OSOM_ADMIN_TOKEN on this server. Reloading locks the console."}
                        button {r#type:"submit","Open console →"}
                    }
                }
                p {id:"notice",role:"status"}
                div {id:"console",hidden:true,
                    section {id:"endpoints",class:"tab",
                        aside {
                            div {class:"heading", h2 {"Endpoints"} button {id:"new-endpoint","＋ Add endpoint"}}
                            label {class:"search",span {class:"sr","Find endpoint"} input {id:"find",r#type:"search",placeholder:"Search endpoints…"}}
                            div {id:"endpoint-list"}
                        }
                        div {class:"workspace",
                            div {id:"welcome",class:"sheet"}
                            form {id:"endpoint-form",hidden:true,novalidate:true,autocomplete:"off",
                                div {class:"heading",
                                    div {span {class:"eyebrow",id:"version"} h1 {id:"endpoint-heading"}}
                                    div {class:"actions",
                                        button {id:"show-jobs",r#type:"button",class:"secondary","History ↗"}
                                        button {id:"cancel-endpoint",r#type:"button",class:"secondary","Cancel"}
                                        button {r#type:"submit","Save endpoint"}
                                    }
                                }
                                div {id:"endpoint-errors",class:"errors",tabindex:"-1",hidden:true}
                                section {class:"sheet",
                                    div {class:"grid",
                                        label {"Endpoint name" input {name:"name",required:true,placeholder:"invoices"}}
                                        label {"Input" select {name:"input_format",option {value:"json","JSON"} option {value:"csv","CSV"}}}
                                        label {"Caller token variable" input {name:"token_env",placeholder:"Admin only"}}
                                    }
                                    div {class:"actions",
                                        label {class:"check",input {name:"enabled",r#type:"checkbox"} "Enabled"}
                                        label {class:"check",input {name:"allow_extra_fields",r#type:"checkbox"} "Allow extra fields"}
                                    }
                                }
                                section {class:"sheet mapper",
                                    div {class:"heading",
                                        h2 {id:"mapping-heading",tabindex:"-1","Inbound fields → columns"}
                                        span {id:"counts"}
                                    }
                                    p {"Leave a column blank to validate without writing. Map at least one column."}
                                    div {id:"field-rows"}
                                    button {id:"add-field",class:"secondary",r#type:"button","＋ Add field"}
                                }
                                section {class:"sheet",
                                    h2 {"Database destination"}
                                    div {class:"grid",
                                        label {"Engine" select {name:"engine",option {value:"sqlite","SQLite"} option {value:"postgres","PostgreSQL"} option {value:"mysql","MySQL"}}}
                                        label {span {id:"db-label","SQLite file"} input {name:"database",required:true}}
                                        label {"Table" input {name:"table",required:true}}
                                        label {class:"remote","Server" input {name:"host",placeholder:"db.example.internal"}}
                                        label {class:"remote","Port" input {name:"port",r#type:"number",min:"0",max:"65535",placeholder:"Default"}}
                                        label {class:"remote","Username" input {name:"username"}}
                                        label {class:"remote","Password variable" input {name:"password_env",placeholder:"DB_PASSWORD"}}
                                    }
                                    label {class:"check",input {name:"create_table",r#type:"checkbox"} "Create table if missing"}
                                }
                                details {id:"options",class:"sheet",
                                    summary {"Fallback and archiving"}
                                    p {"Only unmatched input goes to the selected model. Use environment variable names for credentials."}
                                    label {"LLM connection" select {name:"provider",id:"fallback-provider"}}
                                    label {"Extraction instructions" textarea {name:"instructions",rows:"3"}}
                                    label {class:"check",input {name:"archive_raw",r#type:"checkbox"} "Archive original request bytes"}
                                    label {"Archive SQLite file" input {name:"raw_database"}}
                                }
                                div {class:"heading",
                                    button {id:"delete-endpoint",r#type:"button",class:"danger","Delete endpoint"}
                                    button {r#type:"submit","Save endpoint"}
                                }
                            }
                        }
                    }
                    section {id:"providers",class:"tab",hidden:true,
                        div {class:"heading",h1 {"LLM connections"} button {id:"new-provider","＋ Add connection"}}
                        p {"Matching input goes directly to your database. Only unmatched input needs a fallback."}
                        form {id:"provider-form",class:"sheet",hidden:true,novalidate:true,autocomplete:"off",
                                h2 {"Connection settings"} div {id:"provider-errors",class:"errors",tabindex:"-1",hidden:true}
                                div {class:"grid",
                                    label {"Connection name" input {name:"name",required:true}}
                                    label {"Provider" select {name:"kind",option {value:"openai","OpenAI"} option {value:"anthropic","Anthropic"} option {value:"gemini","Google Gemini"} option {value:"ollama","Local Ollama"} option {value:"openai_compatible","OpenAI-compatible / local"}}}
                                    label {"Base URL" input {name:"base_url",r#type:"url",required:true,placeholder:"https://api.openai.com/v1"}}
                                    label {"Model" input {name:"model",required:true,placeholder:"Model available in your account"}}
                                    label {"API key variable name" input {name:"api_key_env",placeholder:"OPENAI_API_KEY"}}
                                }
                                div {class:"actions",button {r#type:"submit","Save connection"} button {id:"cancel-provider",r#type:"button",class:"secondary","Cancel"}}
                            }
                        div {id:"provider-list"}
                    }
                    section {id:"history",class:"tab",hidden:true,
                        div {class:"heading",h1 {"Attempt history"} button {id:"refresh-history","Refresh"}}
                        p {"Latest 200 requests and events · UTC. Retries reuse the original settings. Send a new request to use a changed mapping."}
                        div {class:"filters",
                            label {"Endpoint" select {id:"filter-name"}}
                            label {"Request state" select {id:"filter-state",
                                option {value:"","All states"} option {value:"failed","Failed"} option {value:"succeeded","Succeeded"} option {value:"pending","In progress"}
                            }}
                            span {id:"result-count",role:"status"}
                        }
                        div {id:"job-list"}
                        details {class:"sheet",summary {"Activity log"} div {id:"event-list"}}
                    }
                }
            }
        }
    });
    format!("<!doctype html><html lang=\"en\">{body}</html>")
}
