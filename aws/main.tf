# interop-harness (peermatrix binary) on AWS (milestone 4 plan).
# Nothing here runs all the time: a runner instance exists only while a lane runs,
# then powers itself off and terminates. What stays is ECR storage, an S3 bucket
# and (optionally) two schedules.

data "aws_caller_identity" "me" {}
data "aws_partition" "p" {}

locals {
  account  = data.aws_caller_identity.me.account_id
  part     = data.aws_partition.p.partition
  registry = "${local.account}.dkr.ecr.${var.region}.amazonaws.com"
  bucket   = "${var.name}-results-${local.account}-${var.region}"
  # Repos: one per image id, plus the legacy redis proxy image.
  repos = toset(concat([for id in var.impl_ids : "${var.name}/${id}"], ["${var.name}/redis-proxy"]))
  # redis for the shared test network, pulled through ECR from ECR Public instead of Docker Hub.
  redis_image = "${local.registry}/${var.name}-ecr-public/docker/library/redis:7-alpine"
}

# ---------------------------------------------------------------- network
# Default VPC, public subnet, no NAT gateway (a NAT gateway alone would cost ~$32/month).
# The security group allows no inbound traffic at all; shells go through Session Manager.

data "aws_vpc" "default" {
  default = true
}

data "aws_subnets" "default" {
  filter {
    name   = "vpc-id"
    values = [data.aws_vpc.default.id]
  }
  filter {
    name   = "default-for-az"
    values = ["true"]
  }
}

resource "aws_security_group" "runner" {
  name        = "${var.name}-runner"
  description = "peermatrix runner: no inbound, all outbound"
  vpc_id      = data.aws_vpc.default.id

  egress {
    description      = "all outbound (git, apt, Docker Hub, ECR, S3)"
    from_port        = 0
    to_port          = 0
    protocol         = "-1"
    cidr_blocks      = ["0.0.0.0/0"]
    ipv6_cidr_blocks = ["::/0"]
  }
}

# ---------------------------------------------------------------- results bucket

resource "aws_s3_bucket" "results" {
  bucket        = local.bucket
  force_destroy = var.allow_destroy_with_data
}

resource "aws_s3_bucket_public_access_block" "results" {
  bucket                  = aws_s3_bucket.results.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_ownership_controls" "results" {
  bucket = aws_s3_bucket.results.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "results" {
  bucket = aws_s3_bucket.results.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "results" {
  bucket = aws_s3_bucket.results.id
  rule {
    id     = "expire-old-results"
    status = "Enabled"
    filter {
      prefix = "results/"
    }
    expiration {
      days = var.results_retention_days
    }
  }
  rule {
    id     = "abort-incomplete-uploads"
    status = "Enabled"
    filter {}
    abort_incomplete_multipart_upload {
      days_after_initiation = 2
    }
  }
}

# Tools the runner needs that are not in Ubuntu's archive. Uploaded from your machine,
# so the runner never downloads a binary from a release page.
resource "aws_s3_object" "peermatrix" {
  bucket = aws_s3_bucket.results.id
  key    = "bin/peermatrix"
  source = var.peermatrix_binary_path
  etag   = filemd5(var.peermatrix_binary_path)
}

resource "aws_s3_object" "yq" {
  bucket = aws_s3_bucket.results.id
  key    = "bin/yq"
  source = var.yq_binary_path
  etag   = filemd5(var.yq_binary_path)
}

# ---------------------------------------------------------------- image registry

resource "aws_ecr_repository" "img" {
  for_each             = local.repos
  name                 = each.key
  image_tag_mutability = "MUTABLE"
  force_delete         = var.allow_destroy_with_data
  image_scanning_configuration {
    scan_on_push = false
  }
}

resource "aws_ecr_lifecycle_policy" "img" {
  for_each   = aws_ecr_repository.img
  repository = each.value.name
  policy = jsonencode({
    rules = [{
      rulePriority = 1
      description  = "keep the newest fingerprints only"
      selection = {
        tagStatus   = "any"
        countType   = "imageCountMoreThan"
        countNumber = var.images_to_keep
      }
      action = { type = "expire" }
    }]
  })
}

# Pull-through cache for ECR Public (no credentials needed). Used for redis and any
# base image that has an ECR Public mirror, to stay clear of Docker Hub's pull limit.
resource "aws_ecr_pull_through_cache_rule" "ecr_public" {
  ecr_repository_prefix = "${var.name}-ecr-public"
  upstream_registry_url = "public.ecr.aws"
}

# ---------------------------------------------------------------- runner identity

data "aws_iam_policy_document" "ec2_trust" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["ec2.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "runner" {
  name               = "${var.name}-runner"
  assume_role_policy = data.aws_iam_policy_document.ec2_trust.json
}

data "aws_iam_policy_document" "runner" {
  statement {
    sid       = "EcrLogin"
    actions   = ["ecr:GetAuthorizationToken"]
    resources = ["*"]
  }
  statement {
    sid = "EcrPushPullOwnRepos"
    actions = [
      "ecr:BatchCheckLayerAvailability",
      "ecr:BatchGetImage",
      "ecr:GetDownloadUrlForLayer",
      "ecr:DescribeImages",
      "ecr:InitiateLayerUpload",
      "ecr:UploadLayerPart",
      "ecr:CompleteLayerUpload",
      "ecr:PutImage",
    ]
    resources = ["arn:${local.part}:ecr:${var.region}:${local.account}:repository/${var.name}/*"]
  }
  statement {
    sid = "EcrPullThroughCache"
    actions = [
      "ecr:BatchCheckLayerAvailability",
      "ecr:BatchGetImage",
      "ecr:GetDownloadUrlForLayer",
      "ecr:BatchImportUpstreamImage",
      "ecr:CreateRepository",
    ]
    resources = ["arn:${local.part}:ecr:${var.region}:${local.account}:repository/${var.name}-ecr-public/*"]
  }
  statement {
    sid       = "ReadTools"
    actions   = ["s3:GetObject"]
    resources = ["${aws_s3_bucket.results.arn}/bin/*"]
  }
  statement {
    sid       = "ReadWriteResultsAndState"
    actions   = ["s3:GetObject", "s3:PutObject"]
    resources = ["${aws_s3_bucket.results.arn}/results/*", "${aws_s3_bucket.results.arn}/state/*"]
  }
  statement {
    sid       = "ListOwnPrefixes"
    actions   = ["s3:ListBucket"]
    resources = [aws_s3_bucket.results.arn]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["results/*", "state/*"]
    }
  }
  dynamic "statement" {
    for_each = var.dockerhub_secret_arn == "" ? [] : [1]
    content {
      sid       = "DockerHubToken"
      actions   = ["secretsmanager:GetSecretValue"]
      resources = [var.dockerhub_secret_arn]
    }
  }
}

resource "aws_iam_role_policy" "runner" {
  name   = "${var.name}-runner"
  role   = aws_iam_role.runner.id
  policy = data.aws_iam_policy_document.runner.json
}

resource "aws_iam_role_policy_attachment" "ssm" {
  count      = var.enable_ssm ? 1 : 0
  role       = aws_iam_role.runner.name
  policy_arn = "arn:${local.part}:iam::aws:policy/AmazonSSMManagedInstanceCore"
}

resource "aws_iam_instance_profile" "runner" {
  name = "${var.name}-runner"
  role = aws_iam_role.runner.name
}

# ---------------------------------------------------------------- runner template

data "aws_ssm_parameter" "ubuntu" {
  name = "/aws/service/canonical/ubuntu/server/24.04/stable/current/amd64/hvm/ebs-gp3/ami-id"
}

resource "aws_launch_template" "runner" {
  name                                 = "${var.name}-runner"
  image_id                             = data.aws_ssm_parameter.ubuntu.value
  instance_type                        = var.instance_type
  instance_initiated_shutdown_behavior = "terminate"
  update_default_version               = true

  iam_instance_profile {
    arn = aws_iam_instance_profile.runner.arn
  }

  network_interfaces {
    associate_public_ip_address = true
    subnet_id                   = sort(data.aws_subnets.default.ids)[0]
    security_groups             = [aws_security_group.runner.id]
    delete_on_termination       = true
  }

  block_device_mappings {
    device_name = "/dev/sda1"
    ebs {
      volume_size           = var.root_volume_gb
      volume_type           = "gp3"
      encrypted             = true
      delete_on_termination = true
    }
  }

  # IMDSv2 only, hop limit 1 so test containers cannot reach the instance role,
  # and instance tags readable from IMDS (that is how the lane is passed in).
  metadata_options {
    http_endpoint               = "enabled"
    http_tokens                 = "required"
    http_put_response_hop_limit = 1
    instance_metadata_tags      = "enabled"
  }

  dynamic "instance_market_options" {
    for_each = var.use_spot ? [1] : []
    content {
      market_type = "spot"
      spot_options {
        spot_instance_type             = "one-time"
        instance_interruption_behavior = "terminate"
      }
    }
  }

  user_data = base64encode(templatefile("${path.module}/bootstrap.sh.tftpl", {
    region          = var.region
    registry        = local.registry
    name            = var.name
    bucket          = aws_s3_bucket.results.id
    repo_url        = var.unified_testing_repo
    repo_ref        = var.unified_testing_ref
    max_minutes     = var.max_run_minutes
    redis_image     = local.redis_image
    dockerhub_arn   = var.dockerhub_secret_arn
  }))

  tag_specifications {
    resource_type = "instance"
    tags = {
      Name         = "${var.name}-runner"
      project      = "peermatrix-interop"
      peermatrix-lane   = "change"
    }
  }
  tag_specifications {
    resource_type = "volume"
    tags = {
      project = "peermatrix-interop"
    }
  }
}

# ---------------------------------------------------------------- schedules (off by default)

data "aws_iam_policy_document" "scheduler_trust" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["scheduler.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.account]
    }
  }
}

resource "aws_iam_role" "scheduler" {
  count              = var.enable_schedules ? 1 : 0
  name               = "${var.name}-scheduler"
  assume_role_policy = data.aws_iam_policy_document.scheduler_trust.json
}

data "aws_iam_policy_document" "scheduler" {
  # The only thing the scheduler can do: start one runner from this launch template.
  statement {
    sid       = "RunFromTemplateOnly"
    actions   = ["ec2:RunInstances"]
    resources = ["arn:${local.part}:ec2:${var.region}:${local.account}:instance/*"]
    condition {
      test     = "ArnLike"
      variable = "ec2:LaunchTemplate"
      values   = [aws_launch_template.runner.arn]
    }
  }
  statement {
    sid     = "RunInstancesSupportingResources"
    actions = ["ec2:RunInstances"]
    resources = [
      aws_launch_template.runner.arn,
      "arn:${local.part}:ec2:${var.region}::image/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:volume/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:network-interface/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:subnet/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:spot-instances-request/*",
      aws_security_group.runner.arn,
    ]
  }
  statement {
    sid     = "TagAtLaunchOnly"
    actions = ["ec2:CreateTags"]
    resources = [
      "arn:${local.part}:ec2:${var.region}:${local.account}:instance/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:volume/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:network-interface/*",
      "arn:${local.part}:ec2:${var.region}:${local.account}:spot-instances-request/*",
    ]
    condition {
      test     = "StringEquals"
      variable = "ec2:CreateAction"
      values   = ["RunInstances"]
    }
  }
  statement {
    sid       = "PassRunnerRoleToEc2"
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.runner.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ec2.amazonaws.com"]
    }
  }
}

resource "aws_iam_role_policy" "scheduler" {
  count  = var.enable_schedules ? 1 : 0
  name   = "${var.name}-scheduler"
  role   = aws_iam_role.scheduler[0].id
  policy = data.aws_iam_policy_document.scheduler.json
}

locals {
  lanes = var.enable_schedules ? {
    change = var.daily_cron
    full   = var.weekly_cron
  } : {}
}

resource "aws_scheduler_schedule" "lane" {
  for_each                     = local.lanes
  name                         = "${var.name}-${each.key}"
  schedule_expression          = each.value
  schedule_expression_timezone = "UTC"
  flexible_time_window {
    mode = "OFF"
  }
  target {
    arn      = "arn:${local.part}:scheduler:::aws-sdk:ec2:runInstances"
    role_arn = aws_iam_role.scheduler[0].arn
    input = jsonencode({
      MinCount = 1
      MaxCount = 1
      LaunchTemplate = {
        LaunchTemplateId = aws_launch_template.runner.id
        Version          = "$Latest"
      }
      TagSpecifications = [{
        ResourceType = "instance"
        Tags = [
          { Key = "Name", Value = "${var.name}-runner-${each.key}" },
          { Key = "project", Value = "peermatrix-interop" },
          { Key = "peermatrix-lane", Value = each.key },
        ]
      }]
    })
    retry_policy {
      maximum_retry_attempts = 2
    }
  }
}

# ---------------------------------------------------------------- cost guard

resource "aws_budgets_budget" "monthly" {
  count        = var.budget_email == "" ? 0 : 1
  name         = "${var.name}-monthly"
  budget_type  = "COST"
  limit_amount = tostring(var.budget_monthly_usd)
  limit_unit   = "USD"
  time_unit    = "MONTHLY"

  # Counts only resources tagged project=peermatrix-interop. The tag has to be switched on
  # once as a cost allocation tag in Billing (see aws/README.md), or the budget sees $0.
  cost_filter {
    name   = "TagKeyValue"
    values = ["user:project$peermatrix-interop"]
  }

  notification {
    comparison_operator        = "GREATER_THAN"
    threshold                  = 80
    threshold_type             = "PERCENTAGE"
    notification_type          = "ACTUAL"
    subscriber_email_addresses = [var.budget_email]
  }
  notification {
    comparison_operator        = "GREATER_THAN"
    threshold                  = 100
    threshold_type             = "PERCENTAGE"
    notification_type          = "FORECASTED"
    subscriber_email_addresses = [var.budget_email]
  }
}
