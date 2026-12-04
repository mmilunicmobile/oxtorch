def transpose(a):
    """transpose(a: float(N,M)): float(M,N)"""
    return torch.tensor([a[i,j] for i in range(a.shape[0]) for j in range(a.shape[1])])


def matvec(a, b):
    """matvec(a: float(N,M), b: float(M)): float(N)"""
    return a @ b


def ones(a):
    """ones(a: float(N)): float(N)"""
    domain = torch.tensor([None for i in range(a.shape[0])])
    return [(domain[i], 1.0)[1] for i in range(a.shape[0])]

