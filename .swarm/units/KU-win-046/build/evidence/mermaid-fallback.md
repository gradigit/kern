# Mermaid fallback

The same bytes as the diagram fixture except the fence info word: an invalid
or unsupported block renders exactly like the code block it was.

```mermaidx
flowchart TD
  A[Open document] --> B{Parse ok?}
  B -->|yes| C[Lay out]
  B -->|no| D(Code block)
  C --> E[Paint]
  C --> F[Done]
  F --> A
  D -.-> A
  E ==> F
```

Text after the diagram keeps its normal place.
