# Report

```
$ echo hello
hello
$ printf 'a\nb\n'
a
b
```

Text outside blocks is ignored... even with ellipsis.

```
$ echo one \
  two
one two
```

$ echo before
before

```
$ echo 'Ran 3 tests in 1.234s'
Ran 3 tests in 9.999s
```

```
$ echo stale
fresh
```

```
$ printf 'x\ny\n'
x
```

```
$ printf 'solo\n'
one
two
three
```

```
$ cat missing.py
def f(): ...
```

```
-rw-r--r-- 1 u u 17496 f.py
```
