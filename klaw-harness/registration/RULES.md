# Rules for path registration, written before running anything

Sources: H = local-store.hh comment on registerValidPath, S = schema.sql, C = comments in local-store.cc, M = nix-store --verify manual,
Q = sqlite.hh comments, T = the task prompt.

1. AllOrNothing (T, C "roll back the transaction"): an operation that throws leaves the database exactly as it was.
2. CacheMatchesDatabase (C "the path validity registration above is undone"): after an operation ends, the same store object answers
   isValidPath / queryPathInfo as the database does. Only its own writes count; other processes are covered by a time limit on purpose.
3. ReferrersAreInverse (T, S): b is in references(a) exactly when a is in referrers(b).
4. ReferencesAreValid (H "that the paths referenced by it exists"): every reference of a valid path is valid.
5. SameRegistrationIsHarmless (T): registering the same information again changes nothing.
6. NoCycles (T, C "will throw an error if a cycle is detected"): the stored graph has no cycle except self references.
7. LatestReferencesWin (H, by reading only: not stated outright): after re-registration the references are the ones just given.
   The code keeps the union. Union is the default oracle; the strict form is a separate run.
8. InvalidateOnlyUnused (C "cannot delete path because it is in use"): fails exactly when another valid path refers to it.
9. RetryHasNoSideEffects (Q): SQLITE_BUSY at any sqlite call gives the same end result as no SQLITE_BUSY.
10. FailureLeavesStatementsUsable (T): after any other sqlite error at any call, rule 1 holds and later operations behave normally.
11. Serializable (Q, S): when a second connection runs a whole operation in the middle of ours, result and outcomes equal one of the two orders.
12. VerifyReportsAndRemoves (M, C "If we can invalidate them first, then we can invalidate this path as well"): verifyStore does not throw because a
    path is missing on disk; it removes a missing path exactly when no referrer stays valid, and returns true exactly when one had to stay.
