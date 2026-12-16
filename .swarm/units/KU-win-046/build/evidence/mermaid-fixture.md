# Mermaid flowchart

A valid flowchart renders as a diagram; the source is revealed on the caret's line.

```mermaid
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
