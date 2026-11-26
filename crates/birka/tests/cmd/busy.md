# Writing to a locked Store

The test holds an open write transaction while a second process tries to initialize a Project.

```console
$ BIRKA_TEST_WRITE_LOCK=1 birka --json init Demo
? 8
{[..]"code":"busy"[..]}

```
