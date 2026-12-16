use dioxus::prelude::*;

pub fn page() -> String {
    let body = dioxus_ssr::render_element(rsx! {
            head {
                meta {charset:"utf-8"}
                meta {name:"viewport",content:"width=device-width, initial-scale=1"}
                title {"OsomAPI · Data endpoints"}
                link {rel:"stylesheet",href:"/assets/admin.css"}
                script {src:"/assets/admin.js",defer:true}
            }
            body {
                header {div {class:"brand", "OsomAPI"} span {"Data in. Structured records out."} button {id:"logout",r#type:"button","Lock console"}}
                main {
                    section {id:"login",class:"card narrow",
                        h1 {"Manage your data endpoints"}
                        p {"Enter the admin token configured on this service."}
                        form {id:"login-form",
                            label {"Admin token" input {id:"admin-token",r#type:"password",required:true,autocomplete:"current-password"}}
                            button {r#type:"submit","Open console"}
                        }
                    }
                    p {id:"notice",role:"status",""}
                    div {id:"console",hidden:true,
                        nav {button {r#type:"button","data-tab":"endpoints","Endpoints"} button {r#type:"button","data-tab":"providers","LLM connections"} button {r#type:"button","data-tab":"history","Attempt history"}}
                        section {id:"endpoints",class:"tab",
                            div {class:"heading",h1 {"Endpoints"} button {id:"new-endpoint",r#type:"button","+ Add endpoint"}}
                            p {"Matching data goes straight to your database. An optional LLM handles input that needs interpretation."}
                            div {id:"endpoint-list"}
                            form {id:"endpoint-form",class:"card",hidden:true,
                                h2 {id:"endpoint-heading","New endpoint"}
                                div {class:"grid",
                                    label {"Endpoint name" input {name:"name",required:true,placeholder:"invoices",pattern:"[A-Za-z_][A-Za-z0-9_]*"} small {"Available at /your_endpoint_name"}}
                                    label {"Inbound format" select {name:"input_format",option {value:"json","JSON"} option {value:"csv","CSV"}}}
                                    label {"Caller token environment variable" input {name:"token_env",placeholder:"INVOICES_TOKEN"} small {"Leave empty for admin-only access. Token values stay in .env."}}
                                    label {class:"check",input {name:"enabled",r#type:"checkbox",checked:true} "Endpoint enabled"}
                                    label {class:"check",input {name:"allow_extra_fields",r#type:"checkbox"} "Allow extra inbound fields"}
                                }
                                h3 {"Inbound fields → destination columns"}
                                p {"Each row describes one expected field and where to write it. Dates use %Y-%m-%d style formats; decimal format is the allowed number of decimal places."}
                                div {class:"table-scroll",table {thead {tr {th {"Inbound name"} th {"Type"} th {"Format"} th {"Required"} th {"Column"} th {"Type"} th {"Format"} th {"Required"} th {""}}} tbody {id:"field-rows"}}}
                                button {id:"add-field",class:"secondary",r#type:"button","+ Add field mapping"}
                                h3 {"Database destination"}
                                div {class:"grid",
                                    label {"Engine" select {name:"engine",option {value:"sqlite","SQLite · local file"} option {value:"postgres","PostgreSQL"} option {value:"mysql","MySQL"}}}
                                    label {"Server address" input {name:"host",placeholder:"db.example.internal"}}
                                    label {"Port" input {name:"port",r#type:"number",min:"0",max:"65535",placeholder:"Default for selected engine"}}
                                    label {"Database name / SQLite file" input {name:"database",required:true,placeholder:"data/results.db"}}
                                    label {"Table" input {name:"table",required:true,placeholder:"invoices"}}
                                    label {"Username" input {name:"username",autocomplete:"off"}}
                                    label {"Password environment variable" input {name:"password_env",placeholder:"DESTINATION_DB_PASSWORD"}}
                                    label {class:"check",input {name:"create_table",r#type:"checkbox"} "Create table if missing"}
                                }
                                h3 {"Fallback & raw inputs"}
                                div {class:"grid",
                                    label {"LLM fallback connection" select {name:"provider",id:"fallback-provider",option {value:"","None · fail when input does not match"}}}
                                    label {class:"check",input {name:"archive_raw",r#type:"checkbox"} "Archive original request bytes"}
                                    label {"Raw archive SQLite file" input {name:"raw_database",placeholder:"data/raw.db"}}
                                }
                                label {"Extraction instructions (optional)" textarea {name:"instructions",rows:"3",placeholder:"For example: documents contain Polish dates. Do not invent missing values."}}
                                div {class:"actions",button {r#type:"submit","Save endpoint"} button {id:"cancel-endpoint",r#type:"button",class:"secondary","Cancel"}}
                            }
                        }
                        section {id:"providers",class:"tab",hidden:true,
                            div {class:"heading",h1 {"LLM connections"} button {id:"new-provider",r#type:"button","+ Add connection"}}
                            p {"Connections are used only when input fails the endpoint's expected pattern. Valid data never calls an LLM."}
                            div {id:"provider-list"}
                            form {id:"provider-form",class:"card",hidden:true,
                                h2 {"Connection settings"}
                                div {class:"grid",
                                    label {"Connection name" input {name:"name",required:true}}
                                    label {"Provider" select {name:"kind",option {value:"openai","OpenAI"} option {value:"anthropic","Anthropic"} option {value:"gemini","Google Gemini"} option {value:"ollama","Local Ollama"} option {value:"openai_compatible","OpenAI-compatible / local"}}}
                                    label {"Base URL" input {name:"base_url",r#type:"url",required:true,placeholder:"https://api.openai.com/v1"}}
                                    label {"Model" input {name:"model",required:true,placeholder:"Model available in your account"}}
                                    label {"API key environment variable" input {name:"api_key_env",placeholder:"OPENAI_API_KEY"}}
                                }
                                div {class:"actions",button {r#type:"submit","Save connection"} button {id:"cancel-provider",r#type:"button",class:"secondary","Cancel"}}
                            }
                        }
                        section {id:"history",class:"tab",hidden:true,
                            div {class:"heading",h1 {"Attempt history"} button {id:"refresh-history",r#type:"button","Refresh"}}
                            p {"The latest 200 requests, including direct mapping, LLM fallback and failures. Failed requests can be retried after fixing their connection or credentials."}
                            div {id:"job-list",class:"table-scroll"}
                            h2 {"Activity log"} div {id:"event-list",class:"table-scroll"}
                        }
                    }
                }
                footer {"OsomAPI · Configuration changes apply to new requests. Accepted requests keep their original settings."}
            }
    });
    format!("<!doctype html><html lang=\"en\">{body}</html>")
}
