# Chiavi degli aggiornamenti

Le chiavi pubbliche (minisign 2, SLH-DSA) con cui l'editor controlla `latest.json`: `release.pub`, in uso, e
`spare.pub`, di riserva, se la prima si perde. Quelle private non stanno nel repository.

Una versione installata accetta solo le chiavi che aveva quando è uscita: per cambiarne una bisogna
prima pubblicare una versione, firmata con una di quelle di adesso, che contenga la nuova.
