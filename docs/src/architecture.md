# Architecture

The assistant is arranged as an orchestration layer over model interactions,
with the model-facing pieces reached through ports rather than being folded
into the core.

```mermaid
graph TD
    cli[cli] --> runtime[runtime]
    runtime --> session[session]
    session --> provider[delegating_provider]
    provider --> inference[al_inference_runner]
    inference --> template[llama_template]
    runtime --> compaction[compaction]
```

The diagram above is rendered at build time by the mermaid preprocessor; its
presence in the built output is part of what this book's infrastructure is
responsible for.
